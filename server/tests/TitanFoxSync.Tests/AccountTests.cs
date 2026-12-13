using System.Net;
using System.Net.Http.Json;

namespace TitanFoxSync.Tests;

public sealed class AccountTests
{
    [Fact]
    public async Task Info_describes_the_server()
    {
        await using var server = await Harness.Start(config => config.Name = "Maison");
        var info = await server.Client().GetFromJsonAsync("/api/v1/info", AppJson.Default.InfoResponse);
        Assert.Equal("Maison", info!.Name);
        Assert.Equal(SyncService.Protocol, info.Protocol);
        Assert.Equal("open", info.Registration);
    }

    [Fact]
    public async Task An_account_is_created_and_used_from_another_device()
    {
        await using var server = await Harness.Start();
        var account = await server.Register("  Moi@Exemple.FR ");

        // La connexion rend la clé maîtresse scellée et le même sel de dérivation.
        var prelogin = await server.Client().PostAsync("/api/v1/prelogin",
            Harness.Json(new PreloginRequest("moi@exemple.fr"), AppJson.Default.PreloginRequest));
        var kdf = (await Harness.Read(prelogin, AppJson.Default.PreloginResponse)).Kdf;
        Assert.Equal(600_000, kdf.Iterations);

        var session = await server.Login(account with { Login = "MOI@exemple.fr" });
        Assert.Equal(account.AccountId, session.AccountId);
        Assert.NotEqual(account.DeviceId, session.DeviceId);
        Assert.Equal(account.WrappedKey, session.WrappedKey);

        var devices = await server.Client(session.Token).GetFromJsonAsync("/api/v1/devices", AppJson.Default.DeviceResponseArray);
        Assert.Equal(2, devices!.Length);
        Assert.Single(devices, d => d.Current);
    }

    [Fact]
    public async Task Prelogin_does_not_reveal_unknown_accounts()
    {
        await using var server = await Harness.Start();
        async Task<byte[]> Salt(string login)
        {
            var response = await server.Client().PostAsync("/api/v1/prelogin",
                Harness.Json(new PreloginRequest(login), AppJson.Default.PreloginRequest));
            return (await Harness.Read(response, AppJson.Default.PreloginResponse)).Kdf.Salt!;
        }
        Assert.Equal(await Salt("inconnu@exemple.fr"), await Salt("inconnu@exemple.fr"));
        Assert.Equal(16, (await Salt("inconnu@exemple.fr")).Length);
    }

    [Fact]
    public async Task Wrong_password_is_refused()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var response = await server.Client().PostAsync("/api/v1/sessions",
            Harness.Json(new LoginRequest(account.Login, Secrets.Random(32), new DeviceInfo("X", null), null), AppJson.Default.LoginRequest));
        Assert.Equal(HttpStatusCode.Unauthorized, response.StatusCode);
        Assert.Equal("unauthorized", await Harness.ErrorCode(response));
    }

    [Fact]
    public async Task Registration_follows_the_configured_mode()
    {
        await using (var closed = await Harness.Start(config => config.Registration = "closed"))
        {
            var response = await closed.TryRegister("moi@exemple.fr");
            Assert.Equal(HttpStatusCode.Forbidden, response.StatusCode);
            Assert.Equal("registration_closed", await Harness.ErrorCode(response));
        }

        await using var server = await Harness.Start(config => config.Registration = "invite");
        Assert.Equal("invite_required", await Harness.ErrorCode(await server.TryRegister("moi@exemple.fr")));
        Assert.Equal("invite_invalid", await Harness.ErrorCode(await server.TryRegister("moi@exemple.fr", "AAAAA-BBBBB")));

        var invite = await server.Sync.CreateInvite(1, 7, "Famille");
        // Saisie approximative acceptée : minuscules, sans tiret, O pour 0.
        var typed = invite.Code.Replace("-", "").ToLowerInvariant().Replace('0', 'o');
        await server.Register("moi@exemple.fr", typed);
        Assert.Equal("invite_invalid", await Harness.ErrorCode(await server.TryRegister("autre@exemple.fr", invite.Code)));
        // Le code est vérifié avant l'identifiant : sans invitation, on n'apprend rien des comptes existants.
        Assert.Equal("invite_required", await Harness.ErrorCode(await server.TryRegister("MOI@exemple.fr")));
        var second = await server.Sync.CreateInvite(null, null, null);
        Assert.Equal("login_taken", await Harness.ErrorCode(await server.TryRegister("MOI@exemple.fr", second.Code)));
    }

    [Fact]
    public async Task Malformed_requests_get_a_clear_error()
    {
        await using var server = await Harness.Start();
        var response = await server.Client().PostAsJsonAsync("/api/v1/accounts", new { login = "moi@exemple.fr", authKey = "AAAA" });
        Assert.Equal(HttpStatusCode.BadRequest, response.StatusCode);
        Assert.Equal("invalid_request", await Harness.ErrorCode(response));

        var garbage = await server.Client().PostAsync("/api/v1/sessions", new StringContent("{pas du json", System.Text.Encoding.UTF8, "application/json"));
        Assert.Equal(HttpStatusCode.BadRequest, garbage.StatusCode);
        Assert.Equal("invalid_request", await Harness.ErrorCode(garbage));

        var anonymous = await server.Client().GetAsync("/api/v1/account");
        Assert.Equal(HttpStatusCode.Unauthorized, anonymous.StatusCode);
    }

    [Fact]
    public async Task Removing_a_device_signs_it_out()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var laptop = await server.Login(account);

        var rename = await server.Client(account.Token).PatchAsync($"/api/v1/devices/{laptop.DeviceId}",
            Harness.Json(new DeviceRename("Portable du salon"), AppJson.Default.DeviceRename));
        Assert.Equal(HttpStatusCode.NoContent, rename.StatusCode);
        var devices = await server.Client(account.Token).GetFromJsonAsync("/api/v1/devices", AppJson.Default.DeviceResponseArray);
        Assert.Contains(devices!, d => d.Name == "Portable du salon");

        Assert.Equal(HttpStatusCode.NoContent, (await server.Client(account.Token).DeleteAsync($"/api/v1/devices/{laptop.DeviceId}")).StatusCode);
        Assert.Equal(HttpStatusCode.Unauthorized, (await server.Client(laptop.Token).GetAsync("/api/v1/account")).StatusCode);

        // Se déconnecter supprime l'appareil courant.
        Assert.Equal(HttpStatusCode.NoContent, (await server.Client(account.Token).DeleteAsync("/api/v1/sessions/current")).StatusCode);
        Assert.Equal(HttpStatusCode.Unauthorized, (await server.Client(account.Token).GetAsync("/api/v1/account")).StatusCode);
    }

    [Fact]
    public async Task Reconnecting_keeps_the_same_device()
    {
        await using var server = await Harness.Start(config => config.Limits.MaxDevices = 2);
        var account = await server.Register();
        var laptop = await server.Login(account);
        var again = await server.Login(account, "Portable", laptop.DeviceId);
        Assert.Equal(laptop.DeviceId, again.DeviceId);
        Assert.Equal(HttpStatusCode.Unauthorized, (await server.Client(laptop.Token).GetAsync("/api/v1/account")).StatusCode);

        var third = await server.Client().PostAsync("/api/v1/sessions",
            Harness.Json(new LoginRequest(account.Login, account.AuthKey, new DeviceInfo("Tablette", null), null), AppJson.Default.LoginRequest));
        Assert.Equal("too_many_devices", await Harness.ErrorCode(third));
    }

    [Fact]
    public async Task Password_change_keeps_devices_and_the_master_key()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var newKey = Secrets.Random(32);
        var newWrapped = Harness.Wrapped();

        var wrongCurrent = await server.Client(account.Token).PutAsync("/api/v1/account/password",
            Harness.Json(new PasswordChangeRequest(Secrets.Random(32), Harness.Kdf(), newKey, newWrapped), AppJson.Default.PasswordChangeRequest));
        Assert.Equal(HttpStatusCode.Forbidden, wrongCurrent.StatusCode);

        var change = await server.Client(account.Token).PutAsync("/api/v1/account/password",
            Harness.Json(new PasswordChangeRequest(account.AuthKey, Harness.Kdf(), newKey, newWrapped), AppJson.Default.PasswordChangeRequest));
        Assert.Equal(HttpStatusCode.NoContent, change.StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await server.Client(account.Token).GetAsync("/api/v1/account")).StatusCode);

        var session = await server.Login(account with { AuthKey = newKey });
        Assert.Equal(newWrapped, session.WrappedKey);
    }

    [Fact]
    public async Task Recovery_key_sets_a_new_password_and_signs_out_other_devices()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        await server.Write(account.Token, new RecordWrite("history", "a1", [1, 2, 3], null));

        var wrong = await server.Client().PostAsync("/api/v1/recovery/start",
            Harness.Json(new RecoveryStartRequest(account.Login, Secrets.Random(32)), AppJson.Default.RecoveryStartRequest));
        Assert.Equal(HttpStatusCode.Unauthorized, wrong.StatusCode);

        var start = await server.Client().PostAsync("/api/v1/recovery/start",
            Harness.Json(new RecoveryStartRequest(account.Login, account.RecoveryAuthKey), AppJson.Default.RecoveryStartRequest));
        var started = await Harness.Read(start, AppJson.Default.RecoveryStartResponse);
        Assert.Equal(60, started.RecoveryWrappedKey.Length);

        var newKey = Secrets.Random(32);
        var finish = await server.Client().PostAsync("/api/v1/recovery/finish",
            Harness.Json(new RecoveryFinishRequest(started.RecoveryToken, Harness.Kdf(), newKey, Harness.Wrapped(), null, new DeviceInfo("Nouveau PC", "windows")),
                AppJson.Default.RecoveryFinishRequest));
        var session = await Harness.Read(finish, AppJson.Default.SessionResponse);

        Assert.Equal(HttpStatusCode.Unauthorized, (await server.Client(account.Token).GetAsync("/api/v1/account")).StatusCode);
        // Les données restent : la clé maîtresse n'a pas changé.
        Assert.Single((await server.Records(session.Token)).Records);
        await server.Login(account with { AuthKey = newKey });

        // Le jeton de récupération ne sert qu'une fois.
        var replay = await server.Client().PostAsync("/api/v1/recovery/finish",
            Harness.Json(new RecoveryFinishRequest(started.RecoveryToken, Harness.Kdf(), newKey, Harness.Wrapped(), null, null),
                AppJson.Default.RecoveryFinishRequest));
        Assert.Equal(HttpStatusCode.Unauthorized, replay.StatusCode);
    }

    [Fact]
    public async Task Admin_reset_wipes_the_data_and_issues_new_keys()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var write = await server.Write(account.Token, new RecordWrite("history", "a1", [1, 2, 3], null), new RecordWrite("history", "a2", [4], null));
        var code = await server.Sync.CreateResetCode(account.AccountId);
        Assert.NotNull(code);

        ResetRequest Reset(string resetCode) => new(account.Login, resetCode, Harness.Kdf(), Secrets.Random(32), Harness.Wrapped(),
            new RecoveryKeys(Secrets.Random(32), Harness.Wrapped()), new DeviceInfo("PC", "windows"));
        var wrong = await server.Client().PostAsync("/api/v1/reset", Harness.Json(Reset("0000-0000-0000"), AppJson.Default.ResetRequest));
        Assert.Equal(HttpStatusCode.Unauthorized, wrong.StatusCode);

        var reset = await server.Client().PostAsync("/api/v1/reset", Harness.Json(Reset(code!.ToLowerInvariant()), AppJson.Default.ResetRequest));
        var session = await Harness.Read(reset, AppJson.Default.SessionResponse);
        Assert.Equal(HttpStatusCode.Unauthorized, (await server.Client(account.Token).GetAsync("/api/v1/account")).StatusCode);
        Assert.Empty((await server.Records(session.Token)).Records);
        // Un appareil resté sur l'ancienne révision doit tout reprendre.
        var stale = await server.Client(session.Token).GetAsync($"/api/v1/records?since={write.Revision - 1}");
        Assert.Equal(HttpStatusCode.Gone, stale.StatusCode);
        // Le code ne sert qu'une fois.
        var again = await server.Client().PostAsync("/api/v1/reset", Harness.Json(Reset(code), AppJson.Default.ResetRequest));
        Assert.Equal(HttpStatusCode.Unauthorized, again.StatusCode);
    }

    [Fact]
    public async Task Disabled_and_deleted_accounts()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        await server.Sync.SetDisabled(account.AccountId, true);
        var refused = await server.Client(account.Token).GetAsync("/api/v1/account");
        Assert.Equal(HttpStatusCode.Forbidden, refused.StatusCode);
        Assert.Equal("account_disabled", await Harness.ErrorCode(refused));
        await server.Sync.SetDisabled(account.AccountId, false);

        var request = new HttpRequestMessage(HttpMethod.Delete, "/api/v1/account")
        {
            Content = Harness.Json(new AccountDeleteRequest(account.AuthKey), AppJson.Default.AccountDeleteRequest),
        };
        Assert.Equal(HttpStatusCode.NoContent, (await server.Client(account.Token).SendAsync(request)).StatusCode);
        Assert.Empty(server.Sync.ListAccounts());
    }

    [Fact]
    public async Task Account_limit_closes_registration()
    {
        await using var server = await Harness.Start(config => config.Limits.MaxAccounts = 1);
        await server.Register("un@exemple.fr");
        Assert.Equal("registration_closed", await Harness.ErrorCode(await server.TryRegister("deux@exemple.fr")));
    }
}
