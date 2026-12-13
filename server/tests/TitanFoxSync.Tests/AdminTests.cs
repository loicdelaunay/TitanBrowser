using System.Net;
using System.Text.RegularExpressions;

namespace TitanFoxSync.Tests;

public sealed partial class AdminTests
{
    [Fact]
    public async Task Admin_page_needs_the_password_and_a_form_token()
    {
        await using var server = await Harness.Start(config => config.Admin.PasswordHash = Secrets.HashPassword("motdepasse-admin"));
        var account = await server.Register();
        var client = server.App.GetTestClient();

        var page = await client.GetStringAsync("/admin");
        Assert.Contains("Mot de passe d'administration", page);

        var wrong = await client.PostAsync("/admin/login", new FormUrlEncodedContent([new("password", "faux")]));
        Assert.Equal(HttpStatusCode.Unauthorized, wrong.StatusCode);

        var login = await client.PostAsync("/admin/login", new FormUrlEncodedContent([new("password", "motdepasse-admin")]));
        Assert.Equal(HttpStatusCode.Redirect, login.StatusCode);
        var cookie = login.Headers.GetValues("Set-Cookie").Single().Split(';')[0];

        var dashboard = await Get(client, "/admin", cookie);
        Assert.Contains(account.Login, dashboard);
        var csrf = CsrfPattern().Match(dashboard).Groups[1].Value;
        Assert.NotEmpty(csrf);

        // Sans le jeton du formulaire : refusé.
        var forged = await Post(client, $"/admin/accounts/{account.AccountId}/disable", cookie, []);
        Assert.Equal(HttpStatusCode.Forbidden, forged.StatusCode);
        Assert.False(server.Sync.ListAccounts().Single().Disabled);

        var disabled = await Post(client, $"/admin/accounts/{account.AccountId}/disable", cookie, [new("csrf", csrf)]);
        Assert.Equal(HttpStatusCode.Redirect, disabled.StatusCode);
        Assert.True(server.Sync.ListAccounts().Single().Disabled);

        var reset = await Post(client, $"/admin/accounts/{account.AccountId}/reset", cookie, [new("csrf", csrf)]);
        Assert.Matches(@"[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}", await reset.Content.ReadAsStringAsync());
        Assert.True(server.Sync.ListAccounts().Single().ResetPending);

        await Post(client, "/admin/invites", cookie, [new("csrf", csrf), new("uses", "3"), new("note", "Famille")]);
        Assert.Equal(3, server.Sync.ListInvites().Single().MaxUses);
    }

    [Fact]
    public async Task Admin_page_can_be_turned_off()
    {
        await using var server = await Harness.Start(config => config.Admin.Enabled = false);
        var response = await server.App.GetTestClient().GetAsync("/admin");
        Assert.Equal(HttpStatusCode.NotFound, response.StatusCode);
    }

    [Fact]
    public void Admin_password_hashes_verify()
    {
        var hash = Secrets.HashPassword("correct horse");
        Assert.True(Secrets.VerifyPassword("correct horse", hash));
        Assert.False(Secrets.VerifyPassword("Correct horse", hash));
        Assert.False(Secrets.VerifyPassword("correct horse", "n'importe quoi"));
    }

    [Fact]
    public void Codes_are_readable_and_forgiving()
    {
        var code = Secrets.Code(2, 5);
        Assert.Matches("^[0-9A-HJKMNP-TV-Z]{5}-[0-9A-HJKMNP-TV-Z]{5}$", code);
        Assert.Equal("K7Q201", Secrets.NormalizeCode(" k7q-2oi "));
    }

    [Fact]
    public async Task Config_accepts_comments_and_reports_problems()
    {
        var path = Path.Combine(Path.GetTempPath(), $"titanfox-sync-{Guid.NewGuid():N}.json");
        await File.WriteAllTextAsync(path, """
            {
              // Serveur de la maison
              "name": "Maison",
              "registration": "parfois",
              "urls": ["https://0.0.0.0:8443"],
            }
            """);
        try
        {
            var (config, created) = ServerConfig.LoadOrCreate(path);
            Assert.False(created);
            Assert.Equal("Maison", config.Name);
            var problems = config.Validate();
            Assert.Contains(problems, p => p.Contains("registration"));
            Assert.Contains(problems, p => p.Contains("certificate.path"));
            Assert.EndsWith("titanfox-sync.db", config.DatabasePath(path));
        }
        finally
        {
            File.Delete(path);
        }
    }

    private static async Task<string> Get(HttpClient client, string path, string cookie)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, path);
        request.Headers.Add("Cookie", cookie);
        return await (await client.SendAsync(request)).Content.ReadAsStringAsync();
    }

    private static async Task<HttpResponseMessage> Post(HttpClient client, string path, string cookie, KeyValuePair<string, string>[] form)
    {
        using var request = new HttpRequestMessage(HttpMethod.Post, path) { Content = new FormUrlEncodedContent(form) };
        request.Headers.Add("Cookie", cookie);
        return await client.SendAsync(request);
    }

    [GeneratedRegex("name=\"csrf\" value=\"([^\"]+)\"")]
    private static partial Regex CsrfPattern();
}
