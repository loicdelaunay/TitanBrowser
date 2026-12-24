using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.IO.Compression;
using System.Net;
using System.Net.Http.Headers;
using System.Net.Sockets;
using System.Text.Json;
using SkiaSharp;

namespace TitanFoxSync;

/// <summary>
/// Optimisation réseau (PROTOCOLE.md, § 7) : télécharge une ressource publique à
/// la place d'un appareil mal connecté, réduit les images et compresse le reste.
/// Aucun cookie ne passe par ici, rien n'est gardé ni journalisé. Dès qu'une
/// ressource ne s'y prête pas, la réponse est « à charger en direct » (HTTP 204).
/// </summary>
public sealed class Optimizer : IDisposable
{
    public const string ContentType = "application/vnd.titanfox.optimized";
    public const string DirectHeader = "X-TitanFox-Direct";
    private const int MaxRedirects = 5;
    private const int MaxPixels = 40_000_000;
    private const int RequestsPerAccount = 16;

    /// <summary>En-têtes propres au transport, à la session ou au contenu d'origine : jamais transmis.</summary>
    private static readonly HashSet<string> Dropped = new(StringComparer.OrdinalIgnoreCase)
    {
        "Set-Cookie", "Set-Cookie2", "Content-Length", "Content-Encoding", "Content-Type", "Transfer-Encoding", "Connection",
        "Keep-Alive", "Upgrade", "Trailer", "Proxy-Authenticate", "Proxy-Authorization", "Alt-Svc", "Accept-Ranges", "ETag",
        "Report-To", "Reporting-Endpoints", "NEL", "Server", "Via", "Date", "Age", "Link", "Location", "Clear-Site-Data",
    };

    /// <summary>Les seuls utiles à une image, un style ou un script.</summary>
    private static readonly HashSet<string> ResourceHeaders = new(StringComparer.OrdinalIgnoreCase)
    {
        "Cache-Control", "Expires", "Vary", "Access-Control-Allow-Origin", "Access-Control-Allow-Credentials", "Timing-Allow-Origin",
        "Cross-Origin-Resource-Policy", "X-Content-Type-Options", "Content-Security-Policy", "SourceMap",
    };

    private readonly OptimizeConfig config;
    private readonly bool enabled;
    private readonly long maxBytes;
    private readonly HttpClient http;
    private readonly SemaphoreSlim encoders = new(Math.Max(1, Environment.ProcessorCount));
    private readonly ConcurrentDictionary<string, Usage> usages = new();

    public Optimizer(ServerConfig server)
    {
        config = server.Optimize;
        enabled = server.OptimizeEnabled;
        maxBytes = config.MaxResourceMegabytes * 1024L * 1024L;
        http = new HttpClient(new SocketsHttpHandler
        {
            AllowAutoRedirect = false,
            UseCookies = false,
            UseProxy = false,
            AutomaticDecompression = DecompressionMethods.None,
            ConnectTimeout = TimeSpan.FromSeconds(8),
            PooledConnectionLifetime = TimeSpan.FromMinutes(2),
            MaxConnectionsPerServer = 16,
            ConnectCallback = Connect,
        })
        {
            Timeout = TimeSpan.FromSeconds(25),
            DefaultRequestVersion = HttpVersion.Version20,
            DefaultVersionPolicy = HttpVersionPolicy.RequestVersionOrLower,
        };
    }

    public void Dispose()
    {
        http.Dispose();
        encoders.Dispose();
    }

    /// <summary>Requêtes en cours et volume du jour d'un compte.</summary>
    private sealed class Usage
    {
        public readonly SemaphoreSlim Slots = new(RequestsPerAccount);
        private DateOnly day;
        private long bytes;

        public long Add(long count)
        {
            lock (Slots)
            {
                var today = DateOnly.FromDateTime(DateTime.UtcNow);
                if (day != today)
                {
                    (day, bytes) = (today, 0);
                }
                return bytes += count;
            }
        }
    }

    /// <summary>La ressource est à charger en direct ; la raison aide au diagnostic.</summary>
    private sealed class DirectException(string reason) : Exception(reason);

    private sealed record Fetched(HttpResponseMessage Response, byte[] Body, long WireSize, string? Location) : IDisposable
    {
        public void Dispose() => Response.Dispose();
    }

    public async Task Serve(HttpContext context, Caller caller, OptimizeRequest request)
    {
        if (!enabled)
        {
            throw new ApiError(403, "optimize_disabled", "L'optimisation réseau n'est pas activée sur ce serveur.");
        }
        if (!Uri.TryCreate(request.Url, UriKind.Absolute, out var uri) || !Allowed(uri))
        {
            throw ApiError.Invalid("Adresse http ou https attendue.");
        }
        var kind = request.Kind;
        if (kind is not ("image" or "style" or "script" or "document"))
        {
            throw ApiError.Invalid("« kind » : image, style, script ou document attendu.");
        }
        var cancel = context.RequestAborted;
        var usage = usages.GetOrAdd(caller.AccountId, _ => new Usage());
        await usage.Slots.WaitAsync(cancel);
        try
        {
            if (config.DailyMegabytes > 0 && usage.Add(0) > config.DailyMegabytes * 1024L * 1024L)
            {
                throw new ApiError(429, "quota_exceeded", "Volume du jour atteint pour l'optimisation réseau.");
            }
            using var fetched = await Fetch(uri, kind, request, cancel);
            usage.Add(fetched.WireSize);
            var (head, body, compress) = await Optimize(fetched, kind, request, cancel);
            await Write(context, head, body, compress, cancel);
        }
        catch (Exception error) when (!context.Response.HasStarted && !cancel.IsCancellationRequested
            && error is DirectException or HttpRequestException or IOException or InvalidDataException or OperationCanceledException or SocketException)
        {
            context.Response.StatusCode = StatusCodes.Status204NoContent;
            context.Response.Headers[DirectHeader] = error is DirectException ? error.Message : "unreachable";
        }
        finally
        {
            usage.Slots.Release();
        }
    }

    // --- Téléchargement -------------------------------------------------------

    private static bool Allowed(Uri uri) =>
        (uri.Scheme == Uri.UriSchemeHttp || uri.Scheme == Uri.UriSchemeHttps) && uri.UserInfo.Length == 0 && uri.Host.Length > 0;

    private async Task<Fetched> Fetch(Uri uri, string kind, OptimizeRequest request, CancellationToken cancel)
    {
        for (var redirects = 0; ; redirects++)
        {
            using var message = new HttpRequestMessage(HttpMethod.Get, uri);
            void Set(string name, string? value)
            {
                if (!string.IsNullOrEmpty(value) && value.Length <= 4096)
                {
                    message.Headers.TryAddWithoutValidation(name, value);
                }
            }
            Set("User-Agent", request.UserAgent);
            Set("Accept-Language", request.AcceptLanguage);
            Set("Referer", request.Referer);
            Set("Origin", request.Origin);
            Set("Accept-Encoding", "gzip, br");
            Set("Accept", kind switch
            {
                // Pas d'AVIF : le serveur ne saurait pas le réduire.
                "image" => "image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5",
                "style" => "text/css,*/*;q=0.1",
                "document" => "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                _ => "*/*",
            });
            var response = await http.SendAsync(message, HttpCompletionOption.ResponseHeadersRead, cancel);
            try
            {
                if ((int)response.StatusCode is 301 or 302 or 303 or 307 or 308 && response.Headers.Location is { } location)
                {
                    var target = new Uri(uri, location);
                    if (!Allowed(target) || (uri.Scheme == Uri.UriSchemeHttps && target.Scheme != Uri.UriSchemeHttps) || redirects >= MaxRedirects)
                    {
                        throw new DirectException("redirect");
                    }
                    // Un site qui pose un cookie puis redirige attend de le retrouver.
                    if (response.Headers.Contains("Set-Cookie"))
                    {
                        throw new DirectException("cookie");
                    }
                    if (kind == "document")
                    {
                        // Le navigateur doit suivre lui-même : l'adresse de la page change.
                        return new Fetched(response, [], 0, target.AbsoluteUri);
                    }
                    response.Dispose();
                    uri = target;
                    continue;
                }
                // Session ou jeton de formulaire : la page n'est utile qu'avec son cookie.
                // Une image à ne pas garder qui en pose un est propre à la session
                // (captcha) ; les réseaux de diffusion en posent aussi sur de simples photos.
                if (response.Headers.Contains("Set-Cookie")
                    && (kind == "document" || response.Headers.CacheControl is { NoStore: true } or { NoCache: true } or { Private: true }))
                {
                    throw new DirectException("cookie");
                }
                if (response.StatusCode != HttpStatusCode.OK)
                {
                    throw new DirectException("status");
                }
                if (response.Content.Headers.ContentLength > maxBytes)
                {
                    throw new DirectException("too_large");
                }
                await using var stream = await response.Content.ReadAsStreamAsync(cancel);
                var raw = await ReadAll(stream, cancel);
                return new Fetched(response, await Decompress(raw, response.Content.Headers.ContentEncoding, cancel), raw.Length, null);
            }
            catch
            {
                response.Dispose();
                throw;
            }
        }
    }

    /// <summary>Lit au plus la taille permise : une réponse sans fin n'épuise pas la mémoire.</summary>
    private async Task<byte[]> ReadAll(Stream stream, CancellationToken cancel)
    {
        using var buffer = new MemoryStream();
        var chunk = new byte[64 * 1024];
        int read;
        while ((read = await stream.ReadAsync(chunk, cancel)) > 0)
        {
            if (buffer.Length + read > maxBytes)
            {
                throw new DirectException("too_large");
            }
            buffer.Write(chunk, 0, read);
        }
        return buffer.ToArray();
    }

    private async Task<byte[]> Decompress(byte[] raw, ICollection<string> encodings, CancellationToken cancel)
    {
        if (encodings.Count == 0 || encodings.All(name => name.Equals("identity", StringComparison.OrdinalIgnoreCase)))
        {
            return raw;
        }
        using var source = new MemoryStream(raw);
        await using Stream decoder = encodings.Count > 1 ? throw new DirectException("encoding") : encodings.First().ToLowerInvariant() switch
        {
            "gzip" or "x-gzip" => new GZipStream(source, CompressionMode.Decompress),
            "br" => new BrotliStream(source, CompressionMode.Decompress),
            _ => throw new DirectException("encoding"),
        };
        return await ReadAll(decoder, cancel);
    }

    /// <summary>
    /// Se connecte à une adresse vérifiée, et pas seulement au nom : un domaine
    /// peut désigner un appareil du réseau local du serveur.
    /// </summary>
    private async ValueTask<Stream> Connect(SocketsHttpConnectionContext context, CancellationToken cancel)
    {
        var host = context.DnsEndPoint.Host;
        var addresses = IPAddress.TryParse(host, out var literal) ? [literal] : await Dns.GetHostAddressesAsync(host, cancel);
        if (!config.AllowPrivateAddresses)
        {
            addresses = [.. addresses.Where(IsPublic)];
        }
        if (addresses.Length == 0)
        {
            throw new DirectException("private_address");
        }
        var socket = new Socket(SocketType.Stream, ProtocolType.Tcp) { NoDelay = true };
        try
        {
            await socket.ConnectAsync(addresses, context.DnsEndPoint.Port, cancel);
            return new NetworkStream(socket, ownsSocket: true);
        }
        catch
        {
            socket.Dispose();
            throw;
        }
    }

    /// <summary>Adresse joignable sur Internet : ni locale, ni privée, ni réservée.</summary>
    public static bool IsPublic(IPAddress address)
    {
        if (address.IsIPv4MappedToIPv6)
        {
            address = address.MapToIPv4();
        }
        var b = address.GetAddressBytes();
        if (address.AddressFamily == AddressFamily.InterNetwork)
        {
            return b[0] switch
            {
                0 or 10 or 127 or >= 224 => false,
                100 => b[1] is < 64 or > 127,
                169 => b[1] != 254,
                172 => b[1] is < 16 or > 31,
                192 => b[1] != 168 && !(b[1] == 0 && b[2] is 0 or 2) && !(b[1] == 88 && b[2] == 99),
                198 => b[1] is not (18 or 19) && !(b[1] == 51 && b[2] == 100),
                203 => !(b[1] == 0 && b[2] == 113),
                _ => true,
            };
        }
        // Seul 2000::/3 est attribué ; 6to4, Teredo et la documentation en
        // sortent, car ils peuvent cacher une adresse IPv4 privée.
        return (b[0] & 0xE0) == 0x20
            && !(b[0] == 0x20 && b[1] == 0x02)
            && !(b[0] == 0x20 && b[1] == 0x01 && b[2] == 0 && b[3] == 0)
            && !(b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0D && b[3] == 0xB8);
    }

    // --- Réduction ------------------------------------------------------------

    private async Task<(OptimizedHead Head, byte[] Body, bool Compress)> Optimize(
        Fetched fetched, string kind, OptimizeRequest request, CancellationToken cancel)
    {
        if (fetched.Location is not null)
        {
            return (new OptimizedHead((int)fetched.Response.StatusCode, [], 0, fetched.Location), [], false);
        }
        var type = fetched.Response.Content.Headers.ContentType?.ToString() ?? "";
        var media = type.Split(';')[0].Trim().ToLowerInvariant();
        var body = fetched.Body;
        var compress = true;
        switch (kind)
        {
            case "document" when media is not ("text/html" or "application/xhtml+xml"):
                throw new DirectException("not_html");
            case "image" when !media.StartsWith("image/", StringComparison.Ordinal):
                // Souvent une page de connexion : l'image demande un compte.
                throw new DirectException("not_image");
            case "image" when media != "image/svg+xml":
                compress = false;
                await encoders.WaitAsync(cancel);
                try
                {
                    var quality = Math.Clamp(request.Quality ?? 50, 10, 90);
                    var maxWidth = Math.Clamp(request.MaxWidth ?? 0, 0, 8192);
                    if (await Task.Run(() => Shrink(body, quality, maxWidth), cancel) is { } smaller)
                    {
                        (body, type) = (smaller, "image/webp");
                    }
                }
                finally
                {
                    encoders.Release();
                }
                break;
        }
        var headers = new List<string[]>();
        if (type.Length > 0)
        {
            headers.Add(["Content-Type", type]);
        }
        foreach (var (name, values) in fetched.Response.Headers.Concat(fetched.Response.Content.Headers))
        {
            if (kind == "document" ? !Dropped.Contains(name) : ResourceHeaders.Contains(name))
            {
                headers.AddRange(values.Select(value => new[] { name, value }));
            }
        }
        return (new OptimizedHead(200, [.. headers], fetched.WireSize, null), body, compress);
    }

    /// <summary>Image réencodée en WebP, ou nul si l'original est à garder tel quel.</summary>
    internal static byte[]? Shrink(byte[] original, int quality, int maxWidth)
    {
        // Les petites icônes n'y gagnent rien.
        if (original.Length < 1024)
        {
            return null;
        }
        using var data = SKData.CreateCopy(original);
        using var codec = SKCodec.Create(data);
        // Animation, photo à redresser ou image démesurée : inchangée.
        if (codec is null || codec.FrameCount > 1 || codec.EncodedOrigin != SKEncodedOrigin.TopLeft
            || (long)codec.Info.Width * codec.Info.Height is 0 or > MaxPixels
            || codec.Info.Width > 16383 || codec.Info.Height > 16383)
        {
            return null;
        }
        using var srgb = SKColorSpace.CreateSrgb();
        var alpha = codec.Info.AlphaType == SKAlphaType.Opaque ? SKAlphaType.Opaque : SKAlphaType.Premul;
        var info = new SKImageInfo(codec.Info.Width, codec.Info.Height, SKColorType.Rgba8888, alpha, srgb);
        using var bitmap = new SKBitmap(info);
        if (codec.GetPixels(info, bitmap.GetPixels()) != SKCodecResult.Success)
        {
            return null;
        }
        SKBitmap? resized = null;
        if (maxWidth > 0 && info.Width > maxWidth)
        {
            var height = Math.Max(1, (int)Math.Round((double)info.Height * maxWidth / info.Width));
            resized = bitmap.Resize(info.WithSize(maxWidth, height), new SKSamplingOptions(SKCubicResampler.Mitchell));
        }
        using (resized)
        {
            using var image = SKImage.FromBitmap(resized ?? bitmap);
            using var encoded = image.Encode(SKEncodedImageFormat.Webp, quality);
            return encoded is not null && encoded.Size > 0 && encoded.Size < original.Length ? encoded.ToArray() : null;
        }
    }

    // --- Réponse --------------------------------------------------------------

    /// <summary>
    /// Un octet (1 : la suite est en Brotli), la taille de l'en-tête JSON sur
    /// quatre octets, l'en-tête, puis le contenu. Les en-têtes du site restent
    /// ainsi à l'abri des proxys placés devant le serveur.
    /// </summary>
    private static async Task Write(HttpContext context, OptimizedHead head, byte[] body, bool compress, CancellationToken cancel)
    {
        var json = JsonSerializer.SerializeToUtf8Bytes(head, AppJson.Default.OptimizedHead);
        var frame = new byte[4 + json.Length + body.Length];
        BinaryPrimitives.WriteInt32BigEndian(frame, json.Length);
        json.CopyTo(frame, 4);
        body.CopyTo(frame, 4 + json.Length);
        if (compress)
        {
            using var output = new MemoryStream();
            await using (var brotli = new BrotliStream(output, new BrotliCompressionOptions { Quality = frame.Length < 512 * 1024 ? 9 : 6 }, leaveOpen: true))
            {
                await brotli.WriteAsync(frame, cancel);
            }
            frame = output.ToArray();
        }
        context.Response.ContentType = ContentType;
        context.Response.ContentLength = frame.Length + 1;
        context.Response.Headers.CacheControl = "no-store";
        await context.Response.Body.WriteAsync(new[] { compress ? (byte)1 : (byte)0 }, cancel);
        await context.Response.Body.WriteAsync(frame, cancel);
    }
}
