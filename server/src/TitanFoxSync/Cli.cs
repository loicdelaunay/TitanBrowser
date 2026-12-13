using Microsoft.Extensions.Logging.Abstractions;

namespace TitanFoxSync;

/// <summary>Commandes de l'exécutable (« titanfox-sync help »).</summary>
public static class Cli
{
    private const string Help = """
        TitanFox Sync : serveur de synchronisation auto-hébergé de TitanFox.

        Utilisation : titanfox-sync [commande] [--config chemin]

          (sans commande)                  lance le serveur
          init                             crée la configuration par défaut
          admin password                   définit le mot de passe de la page /admin
          users list                       liste les comptes
          users disable <identifiant>      désactive un compte (ses appareils sont déconnectés)
          users enable <identifiant>       réactive un compte
          users delete <identifiant>       supprime un compte et ses données
          users reset <identifiant>        donne un code de réinitialisation (24 h)
          invites list                     liste les codes d'invitation
          invites create [--uses N] [--days J] [--note texte]
                                           crée un code d'invitation
          invites delete <code>            supprime un code d'invitation
          version                          affiche la version

        La configuration est lue dans titanfox-sync.json, à côté de l'exécutable,
        sauf avec --config ou la variable TITANFOX_SYNC_CONFIG.
        """;

    public static async Task<int> Run(string[] args)
    {
        var arguments = args.ToList();
        var configPath = TakeOption(arguments, "--config")
            ?? Environment.GetEnvironmentVariable("TITANFOX_SYNC_CONFIG")
            ?? Path.Combine(AppContext.BaseDirectory, "titanfox-sync.json");
        try
        {
            return arguments.FirstOrDefault() switch
            {
                null or "serve" => await Serve(configPath),
                "init" => Init(configPath),
                "admin" when arguments.ElementAtOrDefault(1) == "password" => AdminPassword(configPath),
                "users" => await Users(configPath, arguments.Skip(1).ToList()),
                "invites" => await Invites(configPath, arguments.Skip(1).ToList()),
                "version" or "--version" => Print($"titanfox-sync {SyncService.Version}"),
                "help" or "--help" or "-h" or "/?" => Print(Help),
                _ => Fail($"Commande inconnue : {string.Join(' ', arguments)}\n\n{Help}"),
            };
        }
        catch (Exception error) when (error is ApiError or IOException or InvalidDataException or InvalidOperationException
                                          or System.Text.Json.JsonException or UnauthorizedAccessException)
        {
            return Fail(error.Message);
        }
    }

    private static async Task<int> Serve(string configPath)
    {
        var (config, created) = Load(configPath);
        if (config is null)
        {
            return 1;
        }
        var app = SyncServer.Build(config, config.DatabasePath(configPath), configPath);
        var log = app.Services.GetRequiredService<ILoggerFactory>().CreateLogger("TitanFoxSync");
        if (created)
        {
            log.LogInformation("Configuration par défaut créée : {Path}", Path.GetFullPath(configPath));
        }
        var sync = app.Services.GetRequiredService<SyncService>();
        if (await sync.EnsureFirstInvite() is { } invite)
        {
            log.LogWarning("Premier démarrage : code d'invitation {Code} ({Uses} comptes). D'autres : « titanfox-sync invites create ».",
                invite.Code, invite.MaxUses);
        }
        if (config.Admin.Enabled && config.Admin.PasswordHash.Length == 0)
        {
            log.LogInformation("Page /admin sans mot de passe : définissez-le avec « titanfox-sync admin password ».");
        }
        log.LogInformation("TitanFox Sync {Version} : {Urls} (inscription : {Registration}, base : {Database})",
            SyncService.Version, string.Join(", ", config.Urls), config.Registration, config.DatabasePath(configPath));
        await app.RunAsync();
        return 0;
    }

    private static int Init(string configPath)
    {
        if (File.Exists(configPath))
        {
            return Fail($"{Path.GetFullPath(configPath)} existe déjà.");
        }
        new ServerConfig().Save(configPath);
        return Print($"Configuration créée : {Path.GetFullPath(configPath)}");
    }

    private static int AdminPassword(string configPath)
    {
        var (config, _) = Load(configPath);
        if (config is null)
        {
            return 1;
        }
        var password = ReadSecret("Nouveau mot de passe d'administration : ");
        if (password.Length < 8)
        {
            return Fail("Le mot de passe doit faire au moins 8 caractères.");
        }
        if (!Console.IsInputRedirected && ReadSecret("Confirmez : ") != password)
        {
            return Fail("Les deux saisies diffèrent.");
        }
        config.Admin.PasswordHash = Secrets.HashPassword(password);
        config.Save(configPath);
        return Print("Mot de passe enregistré. Page d'administration : /admin.");
    }

    private static async Task<int> Users(string configPath, List<string> args)
    {
        var sync = OpenService(configPath);
        if (sync is null)
        {
            return 1;
        }
        if (args.FirstOrDefault() is null or "list")
        {
            var accounts = sync.ListAccounts();
            if (accounts.Count == 0)
            {
                return Print("Aucun compte.");
            }
            foreach (var a in accounts)
            {
                Console.WriteLine(
                    $"{a.Login,-32} {(a.Disabled ? "désactivé" : "actif"),-10} {a.Devices,2} appareil(s)  {a.Records,7} enreg.  {a.Bytes / 1024,8} Ko  vu le {Format(a.LastSeen)}");
            }
            return 0;
        }
        if (args.Count < 2)
        {
            return Fail("Précisez l'identifiant du compte.");
        }
        var account = sync.FindAccount(args[1]);
        if (account is null)
        {
            return Fail($"Aucun compte « {args[1]} ».");
        }
        switch (args[0])
        {
            case "disable":
                await sync.SetDisabled(account.Id, true);
                return Print($"{account.Login} est désactivé.");
            case "enable":
                await sync.SetDisabled(account.Id, false);
                return Print($"{account.Login} est réactivé.");
            case "delete":
                await sync.DeleteAccountAsAdmin(account.Id);
                return Print($"{account.Login} est supprimé, avec toutes ses données.");
            case "reset":
                var code = await sync.CreateResetCode(account.Id);
                return Print($"""
                    Code de réinitialisation pour {account.Login} (valable 24 h) : {code}
                    Dans TitanFox : Réglages › Synchronisation › Mot de passe oublié › J'ai un code de l'administrateur.
                    Ses données sur le serveur seront effacées puis renvoyées par ses appareils.
                    """);
            default:
                return Fail($"Commande inconnue : users {args[0]}");
        }
    }

    private static async Task<int> Invites(string configPath, List<string> args)
    {
        var sync = OpenService(configPath);
        if (sync is null)
        {
            return 1;
        }
        switch (args.FirstOrDefault())
        {
            case null or "list":
                var now = Secrets.Now();
                var invites = sync.ListInvites();
                if (invites.Count == 0)
                {
                    return Print("Aucun code d'invitation.");
                }
                foreach (var i in invites)
                {
                    Console.WriteLine(
                        $"{i.Code}  {i.Uses}{(i.MaxUses is { } max ? $"/{max}" : "")} utilisation(s)  expire : {(i.Expires is null ? "jamais" : Format(i.Expires))}{(i.Usable(now) ? "" : "  (épuisé ou expiré)")}  {i.Note}");
                }
                return 0;
            case "create":
                var uses = TakeOption(args, "--uses");
                var days = TakeOption(args, "--days");
                var note = TakeOption(args, "--note");
                var invite = await sync.CreateInvite(
                    uses is null ? null : int.Parse(uses),
                    days is null ? null : int.Parse(days),
                    note);
                return Print($"Code d'invitation : {invite.Code}");
            case "delete" when args.Count > 1:
                return await sync.DeleteInvite(args[1]) ? Print("Code supprimé.") : Fail($"Aucun code « {args[1]} ».");
            default:
                return Fail($"Commande inconnue : invites {string.Join(' ', args)}");
        }
    }

    private static (ServerConfig? Config, bool Created) Load(string configPath)
    {
        var (config, created) = ServerConfig.LoadOrCreate(configPath);
        var problems = config.Validate();
        if (problems.Count > 0)
        {
            Fail($"Configuration invalide ({Path.GetFullPath(configPath)}) :\n  - " + string.Join("\n  - ", problems));
            return (null, created);
        }
        return (config, created);
    }

    /// <summary>Service sans serveur web, pour les commandes d'administration.</summary>
    private static SyncService? OpenService(string configPath)
    {
        var (config, _) = Load(configPath);
        if (config is null)
        {
            return null;
        }
        var database = new Database(config.DatabasePath(configPath));
        var live = new LiveHub(NullLogger<LiveHub>.Instance, new StoppedLifetime());
        return new SyncService(database, config, live);
    }

    private static string? TakeOption(List<string> args, string name)
    {
        var index = args.IndexOf(name);
        if (index < 0 || index + 1 >= args.Count)
        {
            return null;
        }
        var value = args[index + 1];
        args.RemoveRange(index, 2);
        return value;
    }

    private static string ReadSecret(string prompt)
    {
        Console.Write(prompt);
        if (Console.IsInputRedirected)
        {
            return Console.ReadLine() ?? "";
        }
        var password = new System.Text.StringBuilder();
        while (true)
        {
            var key = Console.ReadKey(intercept: true);
            if (key.Key == ConsoleKey.Enter)
            {
                Console.WriteLine();
                return password.ToString();
            }
            if (key.Key == ConsoleKey.Backspace)
            {
                if (password.Length > 0)
                {
                    password.Length--;
                }
            }
            else if (!char.IsControl(key.KeyChar))
            {
                password.Append(key.KeyChar);
            }
        }
    }

    private static string Format(long? milliseconds) =>
        milliseconds is { } ms ? DateTimeOffset.FromUnixTimeMilliseconds(ms).ToLocalTime().ToString("dd/MM/yyyy HH:mm") : "—";

    private static int Print(string message)
    {
        Console.WriteLine(message);
        return 0;
    }

    private static int Fail(string message)
    {
        Console.Error.WriteLine(message);
        return 1;
    }

    /// <summary>Durée de vie factice : les commandes n'ont pas de connexions temps réel.</summary>
    private sealed class StoppedLifetime : IHostApplicationLifetime
    {
        public CancellationToken ApplicationStarted => CancellationToken.None;

        public CancellationToken ApplicationStopping => CancellationToken.None;

        public CancellationToken ApplicationStopped => CancellationToken.None;

        public void StopApplication()
        {
        }
    }
}
