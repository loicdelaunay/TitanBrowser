using System.Text;
using System.Text.Encodings.Web;

namespace TitanFoxSync;

/// <summary>
/// Page d'administration web (/admin) : comptes, invitations, état du serveur.
/// Protégée par le mot de passe défini avec « titanfox-sync admin password »
/// (cookie de session, jeton anti-falsification sur chaque formulaire).
/// </summary>
public static class AdminPage
{
    /// <summary>Fichier de configuration relu à chaque connexion (mot de passe changé sans redémarrer).</summary>
    public sealed record Settings(string? ConfigPath);

    private const string Cookie = "tfsync_admin";
    private static readonly TimeSpan SessionLength = TimeSpan.FromHours(12);

    public static void Map(WebApplication app)
    {
        var admin = app.MapGroup("/admin");
        admin.MapGet("", (HttpContext http, SyncService sync, Database db) =>
        {
            if (Disabled(sync) is { } off)
            {
                return off;
            }
            var session = CurrentSession(http, db);
            return session is null ? Html(LoginForm(sync, null)) : Html(Dashboard(sync, session.Value.Csrf, http.Request.Query["ok"]));
        });

        admin.MapPost("/login", async (HttpContext http, SyncService sync, Database db, Settings settings) =>
        {
            if (Disabled(sync) is { } off)
            {
                return off;
            }
            var form = await http.Request.ReadFormAsync();
            var hash = CurrentHash(sync, settings);
            if (hash.Length == 0 || !Secrets.VerifyPassword(form["password"].ToString(), hash))
            {
                return Html(LoginForm(sync, "Mot de passe incorrect."), StatusCodes.Status401Unauthorized);
            }
            var token = Secrets.NewToken();
            var csrf = Secrets.NewToken();
            await db.WriteAsync((connection, transaction) => connection.Execute(
                "INSERT INTO admin_sessions (hash, csrf, expires) VALUES ($hash, $csrf, $expires)",
                transaction,
                ("$hash", Secrets.HashToken(token)),
                ("$csrf", csrf),
                ("$expires", Secrets.Now() + (long)SessionLength.TotalMilliseconds)));
            http.Response.Cookies.Append(Cookie, token, new CookieOptions
            {
                HttpOnly = true,
                Secure = http.Request.IsHttps,
                SameSite = SameSiteMode.Strict,
                Path = "/admin",
                MaxAge = SessionLength,
            });
            return Results.Redirect("/admin");
        }).RequireRateLimiting(SyncServer.AdminLimit);

        admin.MapPost("/logout", async (HttpContext http, Database db) =>
        {
            if (http.Request.Cookies[Cookie] is { } token)
            {
                await db.WriteAsync((connection, transaction) => connection.Execute(
                    "DELETE FROM admin_sessions WHERE hash = $hash", transaction, ("$hash", Secrets.HashToken(token))));
            }
            http.Response.Cookies.Delete(Cookie, new CookieOptions { Path = "/admin" });
            return Results.Redirect("/admin");
        });

        admin.MapPost("/accounts/{id}/{action}", async (HttpContext http, string id, string action, SyncService sync, Database db) =>
        {
            if (await Authorize(http, sync, db) is { } refused)
            {
                return refused;
            }
            var account = sync.ListAccounts().FirstOrDefault(a => a.Id == id);
            if (account is null)
            {
                return Redirect("Compte introuvable.");
            }
            switch (action)
            {
                case "disable":
                    await sync.SetDisabled(id, true);
                    return Redirect($"Compte {account.Login} désactivé.");
                case "enable":
                    await sync.SetDisabled(id, false);
                    return Redirect($"Compte {account.Login} réactivé.");
                case "delete":
                    await sync.DeleteAccountAsAdmin(id);
                    return Redirect($"Compte {account.Login} supprimé.");
                case "reset":
                    var code = await sync.CreateResetCode(id);
                    return Html(Page("Code de réinitialisation", $"""
                        <section>
                          <h2>Réinitialisation de {E(account.Login)}</h2>
                          <p>Transmettez ce code à la personne concernée. Il est valable 24 heures et ne sera plus affiché.</p>
                          <p class="code">{E(code ?? "")}</p>
                          <p>Dans TitanFox : <em>Réglages › Synchronisation › Mot de passe oublié › J'ai un code de l'administrateur</em>.
                          Ses données sur le serveur seront effacées puis renvoyées par ses appareils.</p>
                          <p><a href="/admin">Retour</a></p>
                        </section>
                        """));
                default:
                    return Results.NotFound();
            }
        });

        admin.MapPost("/invites", async (HttpContext http, SyncService sync, Database db) =>
        {
            if (await Authorize(http, sync, db) is { } refused)
            {
                return refused;
            }
            var form = await http.Request.ReadFormAsync();
            int? uses = int.TryParse(form["uses"], out var u) && u > 0 ? u : null;
            int? days = int.TryParse(form["days"], out var d) && d > 0 ? d : null;
            var invite = await sync.CreateInvite(uses, days, form["note"]);
            return Redirect($"Code d'invitation créé : {invite.Code}");
        });

        admin.MapPost("/invites/{code}/delete", async (HttpContext http, string code, SyncService sync, Database db) =>
        {
            if (await Authorize(http, sync, db) is { } refused)
            {
                return refused;
            }
            await sync.DeleteInvite(code);
            return Redirect("Code d'invitation supprimé.");
        });
    }

    /// <summary>Page d'accueil du serveur (« / ») : de quoi vérifier qu'il répond.</summary>
    public static string Welcome(SyncService sync) => Page("Serveur de synchronisation", $"""
        <section>
          <h2>{E(sync.Config.Name)}</h2>
          <p>Serveur de synchronisation TitanFox {E(SyncService.Version)} : il répond.</p>
          <p>Dans TitanFox, ouvrez <em>Réglages › Synchronisation</em> et indiquez l'adresse de ce serveur.</p>
          <p>Inscription depuis le navigateur : <strong>{E(RegistrationLabel(sync.Config.Registration))}</strong>.</p>
        </section>
        """);

    private static IResult? Disabled(SyncService sync) =>
        sync.Config.Admin.Enabled
            ? null
            : Html(Page("Administration", "<section><p>La page d'administration est désactivée (« admin.enabled » dans la configuration).</p></section>"),
                StatusCodes.Status404NotFound);

    private static string CurrentHash(SyncService sync, Settings settings)
    {
        if (settings.ConfigPath is { } path && File.Exists(path))
        {
            try
            {
                return ServerConfig.LoadOrCreate(path).Config.Admin.PasswordHash;
            }
            catch (Exception)
            {
                // Configuration en cours d'écriture : celle du démarrage sert.
            }
        }
        return sync.Config.Admin.PasswordHash;
    }

    private static (string Csrf, byte[] Hash)? CurrentSession(HttpContext http, Database db)
    {
        if (http.Request.Cookies[Cookie] is not { Length: > 0 } token)
        {
            return null;
        }
        var hash = Secrets.HashToken(token);
        using var connection = db.Open();
        var csrf = connection.Scalar<string?>(
            "SELECT csrf FROM admin_sessions WHERE hash = $hash AND expires >= $now", ("$hash", hash), ("$now", Secrets.Now()));
        return csrf is null ? null : (csrf, hash);
    }

    /// <summary>Session valide et jeton anti-falsification du formulaire ; sinon la réponse à rendre.</summary>
    private static async Task<IResult?> Authorize(HttpContext http, SyncService sync, Database db)
    {
        if (Disabled(sync) is { } off)
        {
            return off;
        }
        var session = CurrentSession(http, db);
        if (session is null)
        {
            return Results.Redirect("/admin");
        }
        var form = await http.Request.ReadFormAsync();
        return form["csrf"] == session.Value.Csrf ? null : Results.StatusCode(StatusCodes.Status403Forbidden);
    }

    private static IResult Redirect(string message) =>
        Results.Redirect("/admin?ok=" + Uri.EscapeDataString(message));

    private static IResult Html(string html, int status = StatusCodes.Status200OK) =>
        Results.Content(html, "text/html; charset=utf-8", Encoding.UTF8, status);

    private static string E(string value) => HtmlEncoder.Default.Encode(value);

    private static string RegistrationLabel(string mode) => mode switch
    {
        "open" => "ouverte à tous",
        "invite" => "sur code d'invitation",
        _ => "fermée",
    };

    private static string Date(long? milliseconds) =>
        milliseconds is { } ms ? DateTimeOffset.FromUnixTimeMilliseconds(ms).ToLocalTime().ToString("dd/MM/yyyy HH:mm") : "—";

    private static string Size(long bytes) => bytes switch
    {
        < 1024 => $"{bytes} o",
        < 1024 * 1024 => $"{bytes / 1024.0:0.0} Ko".Replace('.', ','),
        _ => $"{bytes / (1024.0 * 1024):0.0} Mo".Replace('.', ','),
    };

    private static string LoginForm(SyncService sync, string? error)
    {
        var configured = sync.Config.Admin.PasswordHash.Length > 0;
        var body = configured || error is not null
            ? $"""
              <form method="post" action="/admin/login" class="login">
                <label>Mot de passe d'administration <input type="password" name="password" autofocus required></label>
                <button>Se connecter</button>
                {(error is null ? "" : $"<p class=\"error\">{E(error)}</p>")}
              </form>
              """
            : """
              <p>Aucun mot de passe d'administration n'est défini. Sur le serveur, lancez :</p>
              <pre>titanfox-sync admin password</pre>
              """;
        return Page("Administration", $"<section><h2>{E(sync.Config.Name)}</h2>{body}</section>");
    }

    private static string Dashboard(SyncService sync, string csrf, string? message)
    {
        var now = Secrets.Now();
        var hidden = $"<input type=\"hidden\" name=\"csrf\" value=\"{E(csrf)}\">";
        string Button(string action, string label, string? confirm = null, string css = "") =>
            $"<button formaction=\"{action}\" class=\"{css}\"{(confirm is null ? "" : $" onclick=\"return confirm('{E(JavaScriptEncoder.Default.Encode(confirm))}')\"")}>{label}</button>";

        var accounts = new StringBuilder();
        foreach (var account in sync.ListAccounts())
        {
            var path = $"/admin/accounts/{Uri.EscapeDataString(account.Id)}";
            accounts.Append($"""
                <tr>
                  <td>{E(account.Login)}{(account.Disabled ? " <span class=\"tag\">désactivé</span>" : "")}{(account.ResetPending ? " <span class=\"tag\">réinitialisation en attente</span>" : "")}</td>
                  <td>{Date(account.Created)}</td>
                  <td>{Date(account.LastSeen)}</td>
                  <td>{account.Devices}</td>
                  <td>{account.Records} · {Size(account.Bytes)}</td>
                  <td><form method="post">{hidden}
                    {(account.Disabled ? Button(path + "/enable", "Réactiver") : Button(path + "/disable", "Désactiver"))}
                    {Button(path + "/reset", "Réinitialiser", $"Réinitialiser {account.Login} ? Ses données sur le serveur seront effacées quand il utilisera le code.")}
                    {Button(path + "/delete", "Supprimer", $"Supprimer définitivement {account.Login} et toutes ses données ?", "danger")}
                  </form></td>
                </tr>
                """);
        }
        if (accounts.Length == 0)
        {
            accounts.Append("<tr><td colspan=\"6\">Aucun compte pour l'instant.</td></tr>");
        }

        var invites = new StringBuilder();
        foreach (var invite in sync.ListInvites())
        {
            invites.Append($"""
                <tr class="{(invite.Usable(now) ? "" : "dim")}">
                  <td class="code">{E(invite.Code)}</td>
                  <td>{invite.Uses}{(invite.MaxUses is { } max ? $" / {max}" : "")}</td>
                  <td>{(invite.Expires is null ? "jamais" : Date(invite.Expires))}</td>
                  <td>{E(invite.Note)}</td>
                  <td><form method="post">{hidden}{Button($"/admin/invites/{Uri.EscapeDataString(invite.Code)}/delete", "Supprimer")}</form></td>
                </tr>
                """);
        }
        if (invites.Length == 0)
        {
            invites.Append("<tr><td colspan=\"5\">Aucun code.</td></tr>");
        }

        return Page("Administration", $"""
            <header class="bar">
              <span>{E(sync.Config.Name)} · version {E(SyncService.Version)} · inscription {E(RegistrationLabel(sync.Config.Registration))}</span>
              <form method="post" action="/admin/logout"><button>Se déconnecter</button></form>
            </header>
            {(string.IsNullOrEmpty(message) ? "" : $"<p class=\"ok\">{E(message)}</p>")}
            <section>
              <h2>Comptes</h2>
              <table>
                <tr><th>Identifiant</th><th>Créé</th><th>Dernière activité</th><th>Appareils</th><th>Données</th><th></th></tr>
                {accounts}
              </table>
            </section>
            <section>
              <h2>Codes d'invitation</h2>
              <table>
                <tr><th>Code</th><th>Utilisations</th><th>Expire</th><th>Note</th><th></th></tr>
                {invites}
              </table>
              <form method="post" action="/admin/invites" class="inline">{hidden}
                <label>Utilisations <input type="number" name="uses" min="1" placeholder="illimitées"></label>
                <label>Valable (jours) <input type="number" name="days" min="1" placeholder="toujours"></label>
                <label>Note <input name="note" maxlength="100"></label>
                <button>Créer un code</button>
              </form>
            </section>
            """);
    }

    private static string Page(string title, string body) => $$"""
        <!DOCTYPE html>
        <html lang="fr">
        <head>
          <meta charset="utf-8">
          <meta name="viewport" content="width=device-width, initial-scale=1">
          <title>{{E(title)}} · TitanFox Sync</title>
          <style>
            :root { color-scheme: light dark; --accent: #7c4dff; --line: #8883; }
            body { font: 15px/1.5 system-ui, sans-serif; margin: 0 auto; max-width: 1100px; padding: 24px; }
            h1 { font-size: 20px; margin: 0 0 16px; } h1 span { color: var(--accent); }
            h2 { font-size: 17px; margin: 0 0 12px; }
            section { border: 1px solid var(--line); border-radius: 12px; padding: 16px 20px; margin: 16px 0; }
            table { border-collapse: collapse; width: 100%; } th, td { text-align: left; padding: 6px 8px; border-bottom: 1px solid var(--line); vertical-align: middle; }
            th { font-weight: 600; font-size: 13px; opacity: .7; } tr.dim { opacity: .45; }
            button { font: inherit; padding: 4px 12px; border-radius: 8px; border: 1px solid var(--line); background: transparent; cursor: pointer; margin: 2px; }
            button:hover { border-color: var(--accent); } button.danger:hover { border-color: #d33; color: #d33; }
            input { font: inherit; padding: 4px 8px; border-radius: 8px; border: 1px solid var(--line); background: transparent; }
            .bar { display: flex; justify-content: space-between; align-items: center; gap: 12px; opacity: .85; }
            .inline { display: flex; flex-wrap: wrap; gap: 12px; align-items: end; margin-top: 12px; } .inline label { display: grid; font-size: 13px; }
            .login { display: grid; gap: 12px; max-width: 360px; } .login label { display: grid; gap: 4px; }
            .code { font: 600 18px/1.4 ui-monospace, monospace; letter-spacing: .05em; }
            .ok { padding: 8px 12px; border-radius: 8px; background: #2e7d3222; } .error { color: #d33; }
            .tag { font-size: 12px; padding: 1px 6px; border-radius: 6px; background: #d332; }
          </style>
        </head>
        <body>
          <h1><span>TitanFox</span> Sync</h1>
          {{body}}
        </body>
        </html>
        """;
}
