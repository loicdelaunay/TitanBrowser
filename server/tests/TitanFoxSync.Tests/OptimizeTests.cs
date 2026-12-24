using System.Buffers.Binary;
using System.IO.Compression;
using System.Net;
using System.Text;
using System.Text.Json;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.Logging;
using SkiaSharp;

namespace TitanFoxSync.Tests;

public class OptimizeTests
{
    /// <summary>Petit site local servi par un vrai Kestrel.</summary>
    private sealed class Site : IAsyncDisposable
    {
        private readonly WebApplication app;

        private Site(WebApplication app) => this.app = app;

        public string Url => app.Urls.First();

        public List<string> Seen { get; } = [];

        public static async Task<Site> Start()
        {
            var builder = WebApplication.CreateSlimBuilder();
            builder.Logging.ClearProviders();
            builder.WebHost.UseUrls("http://127.0.0.1:0");
            var app = builder.Build();
            var site = new Site(app);
            app.Use(async (context, next) =>
            {
                lock (site.Seen)
                {
                    site.Seen.Add($"{context.Request.Path} cookie={context.Request.Headers.Cookie} ua={context.Request.Headers.UserAgent} auth={context.Request.Headers.Authorization}");
                }
                await next(context);
            });
            app.MapGet("/photo.png", (HttpContext context) =>
            {
                context.Response.Headers.CacheControl = "max-age=600";
                context.Response.Headers.AccessControlAllowOrigin = "*";
                context.Response.Headers.SetCookie = "suivi=1";
                return Results.Bytes(Photo(800, 600), "image/png");
            });
            app.MapGet("/captcha.png", (HttpContext context) =>
            {
                context.Response.Headers.CacheControl = "no-store";
                context.Response.Headers.SetCookie = "defi=1";
                return Results.Bytes(Photo(200, 80), "image/png");
            });
            app.MapGet("/icone.png", () => Results.Bytes(Photo(4, 4), "image/png"));
            app.MapGet("/prive.png", () => Results.Content("<h1>Connexion</h1>", "text/html"));
            app.MapGet("/page", (HttpContext context) =>
            {
                context.Response.Headers.ContentSecurityPolicy = "default-src 'self'";
                return Results.Content(Page, "text/html; charset=utf-8");
            });
            app.MapGet("/style.css", (HttpContext context) =>
            {
                context.Response.Headers.ContentEncoding = "gzip";
                using var output = new MemoryStream();
                using (var gzip = new GZipStream(output, CompressionMode.Compress, true))
                {
                    gzip.Write(Encoding.UTF8.GetBytes(Css));
                }
                return Results.Bytes(output.ToArray(), "text/css");
            });
            app.MapGet("/ancienne", () => Results.Redirect("/page"));
            app.MapGet("/image-deplacee", () => Results.Redirect("/photo.png"));
            app.MapGet("/boucle", () => Results.Redirect("/boucle"));
            app.MapGet("/formulaire", (HttpContext context) =>
            {
                context.Response.Headers.SetCookie = "jeton=secret";
                return Results.Content(Page, "text/html");
            });
            app.MapGet("/connexion", (HttpContext context) =>
            {
                context.Response.Headers.SetCookie = "etape=1";
                return Results.Redirect("/page");
            });
            app.MapGet("/geant.css", () => Results.Bytes(new byte[2 * 1024 * 1024], "text/css"));
            // Quelques Ko compressés, 50 Mo une fois décompressés.
            app.MapGet("/bombe.css", (HttpContext context) =>
            {
                context.Response.Headers.ContentEncoding = "br";
                using var output = new MemoryStream();
                using (var brotli = new BrotliStream(output, CompressionLevel.Fastest, true))
                {
                    brotli.Write(new byte[50 * 1024 * 1024]);
                }
                return Results.Bytes(output.ToArray(), "text/css");
            });
            await app.StartAsync();
            return site;
        }

        public async ValueTask DisposeAsync() => await app.DisposeAsync();
    }

    private static readonly string Page = "<!doctype html><title>Essai</title>" + string.Concat(Enumerable.Repeat("<p>Un paragraphe répété.</p>", 500));
    private static readonly string Css = string.Concat(Enumerable.Range(0, 400).Select(i => $".c{i} {{ color: #{i:x6}; }}\n"));

    /// <summary>Dégradé bruité : proche d'une photo, donc lourd en PNG.</summary>
    private static byte[] Photo(int width, int height, SKEncodedImageFormat format = SKEncodedImageFormat.Png)
    {
        using var bitmap = new SKBitmap(width, height);
        var random = new Random(1);
        for (var y = 0; y < height; y++)
        {
            for (var x = 0; x < width; x++)
            {
                bitmap.SetPixel(x, y, new SKColor((byte)(x * 200 / width + random.Next(20)), (byte)(y * 200 / height + random.Next(20)), 90));
            }
        }
        using var image = SKImage.FromBitmap(bitmap);
        return image.Encode(format, 95).ToArray();
    }

    private static Task<Harness> Server(Action<OptimizeConfig>? configure = null) => Harness.Start(config =>
    {
        config.Optimize.Mode = "on";
        config.Optimize.MaxResourceMegabytes = 1;
        config.Optimize.AllowPrivateAddresses = true;
        configure?.Invoke(config.Optimize);
    });

    private static async Task<HttpResponseMessage> Ask(Harness server, string token, string url, string kind, int? maxWidth = null) =>
        await server.Client(token).PostAsync("/api/v1/optimize", Harness.Json(
            new OptimizeRequest(url, kind, "TitanFox/Essai", "fr", null, null, 50, maxWidth), AppJson.Default.OptimizeRequest));

    private static async Task<(OptimizedHead Head, byte[] Body, int Wire)> Open(HttpResponseMessage response)
    {
        Assert.Equal(HttpStatusCode.OK, response.StatusCode);
        Assert.Equal(Optimizer.ContentType, response.Content.Headers.ContentType!.MediaType);
        var wire = await response.Content.ReadAsByteArrayAsync();
        var frame = wire[1..];
        if (wire[0] == 1)
        {
            using var output = new MemoryStream();
            using var brotli = new BrotliStream(new MemoryStream(frame), CompressionMode.Decompress);
            await brotli.CopyToAsync(output);
            frame = output.ToArray();
        }
        var length = BinaryPrimitives.ReadInt32BigEndian(frame);
        return (JsonSerializer.Deserialize(frame.AsSpan(4, length), AppJson.Default.OptimizedHead)!, frame[(4 + length)..], wire.Length);
    }

    private static async Task Direct(HttpResponseMessage response, string? reason = null)
    {
        Assert.Equal(HttpStatusCode.NoContent, response.StatusCode);
        var given = response.Headers.GetValues(Optimizer.DirectHeader).Single();
        if (reason is not null)
        {
            Assert.Equal(reason, given);
        }
        await Task.CompletedTask;
    }

    private static string? Header(OptimizedHead head, string name) =>
        head.Headers.FirstOrDefault(pair => pair[0].Equals(name, StringComparison.OrdinalIgnoreCase))?[1];

    [Fact]
    public async Task Images_shrink_to_webp_and_keep_their_size_in_pixels()
    {
        await using var site = await Site.Start();
        await using var server = await Server();
        var token = (await server.Register()).Token;

        var (head, body, wire) = await Open(await Ask(server, token, site.Url + "/photo.png", "image"));
        Assert.Equal("image/webp", Header(head, "Content-Type"));
        Assert.Equal("max-age=600", Header(head, "Cache-Control"));
        Assert.Equal("*", Header(head, "Access-Control-Allow-Origin"));
        Assert.Null(Header(head, "Set-Cookie"));
        Assert.True(wire * 5 < head.OriginalSize, $"{wire} octets au lieu de {head.OriginalSize}");
        using var decoded = SKBitmap.Decode(body);
        Assert.Equal((800, 600), (decoded.Width, decoded.Height));

        var (_, narrow, _) = await Open(await Ask(server, token, site.Url + "/image-deplacee", "image", 400));
        using var resized = SKBitmap.Decode(narrow);
        Assert.Equal((400, 300), (resized.Width, resized.Height));

        // Petite icône : rendue telle quelle.
        var (icon, bytes, _) = await Open(await Ask(server, token, site.Url + "/icone.png", "image"));
        Assert.Equal("image/png", Header(icon, "Content-Type"));
        Assert.Equal(Photo(4, 4), bytes);
    }

    [Fact]
    public async Task Pages_and_styles_are_compressed_unchanged_without_cookies()
    {
        await using var site = await Site.Start();
        await using var server = await Server();
        var token = (await server.Register()).Token;

        var (head, body, wire) = await Open(await Ask(server, token, site.Url + "/page", "document"));
        Assert.Equal(Page, Encoding.UTF8.GetString(body));
        Assert.Equal("text/html; charset=utf-8", Header(head, "Content-Type"));
        Assert.Equal("default-src 'self'", Header(head, "Content-Security-Policy"));
        Assert.Null(Header(head, "Set-Cookie"));
        Assert.True(wire * 10 < head.OriginalSize);

        var (_, css, _) = await Open(await Ask(server, token, site.Url + "/style.css", "style"));
        Assert.Equal(Css, Encoding.UTF8.GetString(css));

        // Le navigateur suit lui-même les redirections d'une page.
        var (moved, _, _) = await Open(await Ask(server, token, site.Url + "/ancienne", "document"));
        Assert.Equal((302, site.Url + "/page"), (moved.Status, moved.Location));

        Assert.All(site.Seen, line => Assert.Contains("cookie= ua=TitanFox/Essai auth=", line));
        Assert.DoesNotContain(site.Seen, line => line.Contains("Bearer"));
    }

    [Fact]
    public async Task What_does_not_fit_is_loaded_directly()
    {
        await using var site = await Site.Start();
        await using var server = await Server();
        var token = (await server.Register()).Token;
        await Direct(await Ask(server, token, site.Url + "/prive.png", "image"), "not_image");
        await Direct(await Ask(server, token, site.Url + "/icone.png", "document"), "not_html");
        await Direct(await Ask(server, token, site.Url + "/absente.png", "image"), "status");
        await Direct(await Ask(server, token, site.Url + "/boucle", "image"), "redirect");
        await Direct(await Ask(server, token, site.Url + "/connexion", "document"), "cookie");
        await Direct(await Ask(server, token, site.Url + "/formulaire", "document"), "cookie");
        await Direct(await Ask(server, token, site.Url + "/captcha.png", "image"), "cookie");
        await Direct(await Ask(server, token, site.Url + "/geant.css", "style"), "too_large");
        await Direct(await Ask(server, token, site.Url + "/bombe.css", "style"), "too_large");
        await Direct(await Ask(server, token, "http://127.0.0.1:1/x.png", "image"), "unreachable");
    }

    [Fact]
    public async Task The_local_network_stays_out_of_reach()
    {
        await using var site = await Site.Start();
        await using var server = await Server(optimize => optimize.AllowPrivateAddresses = false);
        var token = (await server.Register()).Token;
        var port = new Uri(site.Url).Port;
        foreach (var host in new[] { "127.0.0.1", "localhost", "[::1]", "[::ffff:127.0.0.1]", "0.0.0.0", "2130706433" })
        {
            await Direct(await Ask(server, token, $"http://{host}:{port}/photo.png", "image"));
        }
        Assert.Empty(site.Seen);
    }

    [Theory]
    [InlineData("8.8.8.8", true)]
    [InlineData("172.32.0.1", true)]
    [InlineData("192.0.66.1", true)]
    [InlineData("2606:4700::1111", true)]
    [InlineData("10.0.0.1", false)]
    [InlineData("100.64.0.1", false)]
    [InlineData("169.254.169.254", false)]
    [InlineData("172.16.0.1", false)]
    [InlineData("192.168.1.215", false)]
    [InlineData("224.0.0.1", false)]
    [InlineData("255.255.255.255", false)]
    [InlineData("::", false)]
    [InlineData("::1", false)]
    [InlineData("::ffff:192.168.1.1", false)]
    [InlineData("fe80::1", false)]
    [InlineData("fd00::1", false)]
    [InlineData("64:ff9b::c0a8:101", false)]
    [InlineData("2002:c0a8:101::1", false)]
    [InlineData("2001:db8::1", false)]
    public void Only_public_addresses_are_reached(string address, bool expected) =>
        Assert.Equal(expected, Optimizer.IsPublic(IPAddress.Parse(address)));

    [Fact]
    public async Task Access_needs_an_account_and_an_enabled_server()
    {
        await using var site = await Site.Start();
        await using var server = await Server(optimize => optimize.DailyMegabytes = 1);
        Assert.Equal(HttpStatusCode.Unauthorized, (await Ask(server, "faux", site.Url + "/photo.png", "image")).StatusCode);
        var token = (await server.Register()).Token;
        foreach (var url in new[] { "file:///etc/passwd", "ftp://exemple.fr/", "http://moi:secret@exemple.fr/", "photo.png" })
        {
            Assert.Equal(HttpStatusCode.BadRequest, (await Ask(server, token, url, "image")).StatusCode);
        }
        Assert.Equal(HttpStatusCode.BadRequest, (await Ask(server, token, site.Url + "/photo.png", "video")).StatusCode);

        // Volume du jour : la limite arrête le compte, pas les autres.
        var last = HttpStatusCode.OK;
        for (var i = 0; i < 6 && last == HttpStatusCode.OK; i++)
        {
            last = (await Ask(server, token, site.Url + "/photo.png", "image")).StatusCode;
        }
        Assert.Equal(HttpStatusCode.TooManyRequests, last);
        var other = (await server.Register("autre@exemple.fr")).Token;
        Assert.Equal(HttpStatusCode.OK, (await Ask(server, other, site.Url + "/photo.png", "image")).StatusCode);

        // Inscription ouverte à tous : pas d'optimisation sans décision de l'administrateur.
        await using var open = await Harness.Start();
        var stranger = (await open.Register()).Token;
        Assert.Equal("optimize_disabled", await Harness.ErrorCode(await Ask(open, stranger, site.Url + "/photo.png", "image")));
        Assert.True(new ServerConfig().OptimizeEnabled);
        Assert.False(open.Config.OptimizeEnabled);
    }
}
