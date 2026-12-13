using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text.Json.Serialization.Metadata;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.TestHost;
using Microsoft.Extensions.DependencyInjection;

namespace TitanFoxSync.Tests;

/// <summary>Serveur en mémoire, avec sa base dans un dossier temporaire.</summary>
internal sealed class Harness : IAsyncDisposable
{
    private readonly string directory;

    private Harness(WebApplication app, ServerConfig config, string directory)
    {
        App = app;
        Config = config;
        this.directory = directory;
    }

    public WebApplication App { get; }

    public ServerConfig Config { get; }

    public SyncService Sync => App.Services.GetRequiredService<SyncService>();

    /// <summary>Compte créé par <see cref="Register"/> : de quoi se reconnecter.</summary>
    public sealed record Account(string Login, byte[] AuthKey, string AccountId, string DeviceId, string Token, byte[] WrappedKey, byte[] RecoveryAuthKey);

    public static async Task<Harness> Start(Action<ServerConfig>? configure = null)
    {
        var directory = Path.Combine(Path.GetTempPath(), "titanfox-sync-tests", Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(directory);
        var config = new ServerConfig { Registration = "open", Urls = ["http://localhost"], LogLevel = "Warning" };
        config.Limits.AuthRequestsPerMinute = 1000;
        configure?.Invoke(config);
        var app = SyncServer.Build(config, Path.Combine(directory, "sync.db"), null, builder => builder.WebHost.UseTestServer());
        await app.StartAsync();
        return new Harness(app, config, directory);
    }

    public HttpClient Client(string? token = null)
    {
        var client = App.GetTestClient();
        if (token is not null)
        {
            client.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", token);
        }
        return client;
    }

    public static KdfParams Kdf() => new("pbkdf2-sha256", 600_000, Secrets.Random(16));

    public static byte[] Wrapped() => Secrets.Random(60);

    public async Task<HttpResponseMessage> TryRegister(string login, string? invite = null, string device = "PC du bureau")
    {
        var request = new RegisterRequest(
            login,
            invite,
            Kdf(),
            Secrets.Random(32),
            Wrapped(),
            new RecoveryKeys(Secrets.Random(32), Wrapped()),
            new DeviceInfo(device, "windows"));
        return await Client().PostAsync("/api/v1/accounts", Json(request, AppJson.Default.RegisterRequest));
    }

    public async Task<Account> Register(string login = "moi@exemple.fr", string? invite = null, string device = "PC du bureau")
    {
        var authKey = Secrets.Random(32);
        var wrapped = Wrapped();
        var recovery = Secrets.Random(32);
        var request = new RegisterRequest(
            login, invite, Kdf(), authKey, wrapped, new RecoveryKeys(recovery, Wrapped()), new DeviceInfo(device, "windows"));
        var response = await Client().PostAsync("/api/v1/accounts", Json(request, AppJson.Default.RegisterRequest));
        Assert.Equal(System.Net.HttpStatusCode.Created, response.StatusCode);
        var session = await Read(response, AppJson.Default.SessionResponse);
        return new Account(login, authKey, session.AccountId, session.DeviceId, session.Token, wrapped, recovery);
    }

    public async Task<SessionResponse> Login(Account account, string device = "Portable", string? deviceId = null)
    {
        var response = await Client().PostAsync(
            "/api/v1/sessions",
            Json(new LoginRequest(account.Login, account.AuthKey, new DeviceInfo(device, "linux"), deviceId), AppJson.Default.LoginRequest));
        response.EnsureSuccessStatusCode();
        return await Read(response, AppJson.Default.SessionResponse);
    }

    public async Task<WriteResponse> Write(string token, params RecordWrite[] records)
    {
        var response = await Client(token).PostAsync("/api/v1/records", Json(new WriteRequest(records), AppJson.Default.WriteRequest));
        response.EnsureSuccessStatusCode();
        return await Read(response, AppJson.Default.WriteResponse);
    }

    public async Task<RecordsPage> Records(string token, long since = 0, string query = "")
    {
        var response = await Client(token).GetAsync($"/api/v1/records?since={since}{query}");
        response.EnsureSuccessStatusCode();
        return await Read(response, AppJson.Default.RecordsPage);
    }

    public static JsonContent Json<T>(T value, JsonTypeInfo<T> info) => JsonContent.Create(value, info);

    public static async Task<T> Read<T>(HttpResponseMessage response, JsonTypeInfo<T> info) =>
        (await response.Content.ReadFromJsonAsync(info))!;

    public static async Task<string> ErrorCode(HttpResponseMessage response) =>
        (await response.Content.ReadFromJsonAsync(AppJson.Default.ErrorResponse))!.Error;

    public async ValueTask DisposeAsync()
    {
        await App.StopAsync();
        await App.DisposeAsync();
        Microsoft.Data.Sqlite.SqliteConnection.ClearAllPools();
        try
        {
            Directory.Delete(directory, true);
        }
        catch (IOException)
        {
            // Fichiers encore ouverts sous Windows : le dossier temporaire sera nettoyé plus tard.
        }
    }
}
