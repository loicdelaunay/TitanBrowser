using System.Net;
using System.Security.Cryptography.X509Certificates;
using System.Threading.RateLimiting;
using Microsoft.AspNetCore.HttpOverrides;
using Microsoft.AspNetCore.Http.Json;

namespace TitanFoxSync;

/// <summary>Assemble le serveur web à partir de la configuration.</summary>
public static class SyncServer
{
    public const string AdminLimit = "admin";

    /// <summary>
    /// Construit l'application. <paramref name="configPath"/> : fichier relu pour
    /// le mot de passe d'administration (nul en test). <paramref name="customize"/>
    /// permet aux tests de remplacer Kestrel par un serveur en mémoire.
    /// </summary>
    public static WebApplication Build(
        ServerConfig config,
        string databasePath,
        string? configPath = null,
        Action<WebApplicationBuilder>? customize = null)
    {
        var builder = WebApplication.CreateSlimBuilder();
        builder.Logging.ClearProviders();
        builder.Logging.AddSimpleConsole(options =>
        {
            options.SingleLine = true;
            options.TimestampFormat = "yyyy-MM-dd HH:mm:ss ";
        });
        builder.Logging.SetMinimumLevel(Enum.TryParse<LogLevel>(config.LogLevel, true, out var level) ? level : LogLevel.Information);
        // Le détail des requêtes d'ASP.NET Core n'apprend rien à l'administrateur.
        builder.Logging.AddFilter("Microsoft.AspNetCore", LogLevel.Warning);

        builder.WebHost.UseKestrelHttpsConfiguration();
        builder.WebHost.UseUrls(config.Urls);
        builder.WebHost.ConfigureKestrel(kestrel =>
        {
            kestrel.AddServerHeader = false;
            kestrel.Limits.MaxRequestBodySize = 32 * 1024 * 1024;
            if (!string.IsNullOrWhiteSpace(config.Certificate.Path) && configPath is not null)
            {
                var certificate = LoadCertificate(config.Certificate, configPath);
                kestrel.ConfigureHttpsDefaults(https => https.ServerCertificate = certificate);
            }
        });

        builder.Services.ConfigureHttpJsonOptions(options =>
            options.SerializerOptions.TypeInfoResolverChain.Insert(0, AppJson.Default));
        builder.Services.Configure<RouteHandlerOptions>(options => options.ThrowOnBadRequest = true);
        builder.Services.AddSingleton(config);
        builder.Services.AddSingleton(new Database(databasePath));
        builder.Services.AddSingleton<LiveHub>();
        builder.Services.AddSingleton<Optimizer>();
        builder.Services.AddSingleton<SyncService>();
        builder.Services.AddSingleton(new AdminPage.Settings(configPath));
        builder.Services.AddHostedService<CleanupService>();
        builder.Services.AddRateLimiter(options =>
        {
            options.OnRejected = async (context, _) =>
                await Api.Write(context.HttpContext, StatusCodes.Status429TooManyRequests, "rate_limited",
                    "Trop de tentatives : réessayez dans une minute.");
            options.AddPolicy(Api.AuthLimit, context => RateLimitPartition.GetFixedWindowLimiter(
                context.Connection.RemoteIpAddress?.ToString() ?? "?",
                _ => new FixedWindowRateLimiterOptions
                {
                    PermitLimit = config.Limits.AuthRequestsPerMinute,
                    Window = TimeSpan.FromMinutes(1),
                }));
            options.AddPolicy(AdminLimit, context => RateLimitPartition.GetFixedWindowLimiter(
                context.Connection.RemoteIpAddress?.ToString() ?? "?",
                _ => new FixedWindowRateLimiterOptions { PermitLimit = 10, Window = TimeSpan.FromMinutes(1) }));
        });
        if (config.Proxy.Enabled)
        {
            builder.Services.Configure<ForwardedHeadersOptions>(options =>
            {
                options.ForwardedHeaders = ForwardedHeaders.XForwardedFor | ForwardedHeaders.XForwardedProto;
                options.KnownProxies.Clear();
                options.KnownIPNetworks.Clear();
                foreach (var address in config.Proxy.Trusted)
                {
                    if (IPAddress.TryParse(address, out var ip))
                    {
                        options.KnownProxies.Add(ip);
                    }
                }
            });
        }
        customize?.Invoke(builder);

        var app = builder.Build();
        if (config.Proxy.Enabled)
        {
            app.UseForwardedHeaders();
        }
        app.Use(Api.Errors);
        app.UseWebSockets(new WebSocketOptions { KeepAliveInterval = TimeSpan.FromSeconds(30) });
        app.UseRateLimiter();
        Api.Map(app);
        AdminPage.Map(app);
        app.MapGet("/", (SyncService sync) => Results.Content(AdminPage.Welcome(sync), "text/html; charset=utf-8"));
        return app;
    }

    /// <summary>Certificat HTTPS : .pfx/.p12, ou certificat et clé PEM.</summary>
    private static X509Certificate2 LoadCertificate(CertificateConfig certificate, string configPath)
    {
        var directory = Path.GetDirectoryName(Path.GetFullPath(configPath)) ?? ".";
        var path = Path.GetFullPath(Path.Combine(directory, certificate.Path));
        var extension = Path.GetExtension(path).ToLowerInvariant();
        if (extension is ".pfx" or ".p12")
        {
            return X509CertificateLoader.LoadPkcs12FromFile(path, string.IsNullOrEmpty(certificate.Password) ? null : certificate.Password);
        }
        var keyPath = string.IsNullOrWhiteSpace(certificate.KeyPath)
            ? null
            : Path.GetFullPath(Path.Combine(directory, certificate.KeyPath));
        using var pem = X509Certificate2.CreateFromPemFile(path, keyPath);
        // Sous Windows, une clé PEM chargée en mémoire doit passer par PKCS#12 pour TLS.
        return X509CertificateLoader.LoadPkcs12(pem.Export(X509ContentType.Pkcs12), null);
    }
}
