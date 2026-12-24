using System.Text.Json;
using System.Text.Json.Serialization;

namespace TitanFoxSync;

/// <summary>
/// Configuration du serveur, lue dans <c>titanfox-sync.json</c> (à côté de
/// l'exécutable par défaut). Les commentaires <c>//</c> y sont permis.
/// </summary>
public sealed class ServerConfig
{
    /// <summary>Nom affiché dans le navigateur.</summary>
    public string Name { get; set; } = "Serveur TitanFox";

    /// <summary>Adresses d'écoute (http:// ou https://).</summary>
    public string[] Urls { get; set; } = ["http://0.0.0.0:8787"];

    /// <summary>Certificat pour écouter en HTTPS sans proxy.</summary>
    public CertificateConfig Certificate { get; set; } = new();

    /// <summary>Derrière un proxy (Caddy, Nginx, Traefik…).</summary>
    public ProxyConfig Proxy { get; set; } = new();

    /// <summary>Base SQLite (chemin relatif au fichier de configuration).</summary>
    public string Database { get; set; } = "titanfox-sync.db";

    /// <summary>Création de compte depuis le navigateur : open, invite ou closed.</summary>
    public string Registration { get; set; } = "invite";

    public AdminConfig Admin { get; set; } = new();

    public LimitsConfig Limits { get; set; } = new();

    /// <summary>Optimisation réseau : pages et images réduites pour les appareils mal connectés.</summary>
    public OptimizeConfig Optimize { get; set; } = new();

    /// <summary>
    /// Optimisation disponible. En « auto », pas sur un serveur ouvert à tous :
    /// des inconnus navigueraient avec l'adresse IP de l'administrateur.
    /// </summary>
    [JsonIgnore]
    public bool OptimizeEnabled => Optimize.Mode == "on" || (Optimize.Mode == "auto" && Registration != "open");

    /// <summary>Durée de vie d'une connexion inutilisée, en jours.</summary>
    public int TokenDays { get; set; } = 180;

    /// <summary>Niveau de journalisation : Debug, Information, Warning, Error.</summary>
    public string LogLevel { get; set; } = "Information";

    /// <summary>Modes d'inscription reconnus.</summary>
    public static readonly string[] RegistrationModes = ["open", "invite", "closed"];

    /// <summary>Vérifie la configuration ; renvoie les problèmes trouvés.</summary>
    public List<string> Validate()
    {
        var problems = new List<string>();
        if (Urls.Length == 0)
        {
            problems.Add("« urls » doit contenir au moins une adresse d'écoute.");
        }
        foreach (var url in Urls)
        {
            if (!Uri.TryCreate(url.Replace("0.0.0.0", "localhost").Replace("*", "localhost").Replace("+", "localhost"), UriKind.Absolute, out var uri)
                || (uri.Scheme != "http" && uri.Scheme != "https"))
            {
                problems.Add($"Adresse d'écoute invalide : « {url} ».");
            }
            else if (uri.Scheme == "https" && string.IsNullOrWhiteSpace(Certificate.Path))
            {
                problems.Add($"« {url} » est en HTTPS : indiquez un certificat dans « certificate.path ».");
            }
        }
        if (!RegistrationModes.Contains(Registration))
        {
            problems.Add($"« registration » vaut « {Registration} » : open, invite ou closed attendu.");
        }
        if (!OptimizeConfig.Modes.Contains(Optimize.Mode))
        {
            problems.Add($"« optimize.mode » vaut « {Optimize.Mode} » : auto, on ou off attendu.");
        }
        if (Optimize.MaxResourceMegabytes is < 1 or > 200 || Optimize.DailyMegabytes < 0)
        {
            problems.Add("« optimize » contient une valeur hors limites.");
        }
        if (TokenDays < 1)
        {
            problems.Add("« tokenDays » doit valoir au moins 1.");
        }
        if (Limits.QuotaMegabytes < 0 || Limits.MaxRecordKilobytes < 1 || Limits.MaxDevices < 1
            || Limits.TombstoneDays < 1 || Limits.MaxAccounts < 0 || Limits.AuthRequestsPerMinute < 1)
        {
            problems.Add("« limits » contient une valeur négative ou nulle.");
        }
        return problems;
    }

    /// <summary>Charge la configuration, ou la crée avec les valeurs par défaut.</summary>
    public static (ServerConfig Config, bool Created) LoadOrCreate(string path)
    {
        if (!File.Exists(path))
        {
            var config = new ServerConfig();
            config.Save(path);
            return (config, true);
        }
        var json = File.ReadAllText(path);
        var loaded = JsonSerializer.Deserialize(json, ConfigJson.Default.ServerConfig)
            ?? throw new InvalidDataException($"{path} est vide.");
        return (loaded, false);
    }

    /// <summary>Écrit la configuration (les commentaires éventuels sont perdus).</summary>
    public void Save(string path)
    {
        var directory = System.IO.Path.GetDirectoryName(System.IO.Path.GetFullPath(path));
        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }
        File.WriteAllText(path, JsonSerializer.Serialize(this, ConfigJson.Default.ServerConfig) + Environment.NewLine);
    }

    /// <summary>Chemin de la base, résolu par rapport au dossier de la configuration.</summary>
    public string DatabasePath(string configPath)
    {
        var directory = System.IO.Path.GetDirectoryName(System.IO.Path.GetFullPath(configPath)) ?? ".";
        return System.IO.Path.GetFullPath(System.IO.Path.Combine(directory, Database));
    }
}

public sealed class CertificateConfig
{
    /// <summary>Certificat .pfx/.p12, ou .pem/.crt accompagné de <see cref="KeyPath"/>.</summary>
    public string Path { get; set; } = "";

    /// <summary>Clé privée PEM (certificat PEM uniquement).</summary>
    public string KeyPath { get; set; } = "";

    /// <summary>Mot de passe du .pfx, s'il en a un.</summary>
    public string Password { get; set; } = "";
}

public sealed class ProxyConfig
{
    /// <summary>Lire l'adresse du client et le schéma dans X-Forwarded-For / X-Forwarded-Proto.</summary>
    public bool Enabled { get; set; }

    /// <summary>Adresses des proxys de confiance.</summary>
    public string[] Trusted { get; set; } = ["127.0.0.1", "::1"];
}

public sealed class AdminConfig
{
    /// <summary>Page d'administration web (/admin).</summary>
    public bool Enabled { get; set; } = true;

    /// <summary>Empreinte du mot de passe, écrite par « titanfox-sync admin password ».</summary>
    public string PasswordHash { get; set; } = "";
}

public sealed class OptimizeConfig
{
    /// <summary>auto (sauf si l'inscription est ouverte à tous), on ou off.</summary>
    public string Mode { get; set; } = "auto";

    /// <summary>Plus grosse ressource traitée, en Mo ; au-delà, le navigateur la charge en direct.</summary>
    public int MaxResourceMegabytes { get; set; } = 20;

    /// <summary>Volume téléchargé par compte et par jour, en Mo (0 : illimité).</summary>
    public int DailyMegabytes { get; set; } = 5000;

    /// <summary>
    /// Autoriser les adresses du réseau local. À laisser à « false » : sinon,
    /// tout compte pourrait atteindre les appareils voisins du serveur.
    /// </summary>
    public bool AllowPrivateAddresses { get; set; }

    public static readonly string[] Modes = ["auto", "on", "off"];
}

public sealed class LimitsConfig
{
    /// <summary>Espace par compte, en Mo (0 : illimité).</summary>
    public int QuotaMegabytes { get; set; } = 200;

    /// <summary>Taille maximale d'un enregistrement chiffré, en Ko.</summary>
    public int MaxRecordKilobytes { get; set; } = 1024;

    /// <summary>Appareils connectés par compte.</summary>
    public int MaxDevices { get; set; } = 20;

    /// <summary>Durée de conservation des suppressions, en jours.</summary>
    public int TombstoneDays { get; set; } = 90;

    /// <summary>Nombre maximal de comptes (0 : illimité).</summary>
    public int MaxAccounts { get; set; }

    /// <summary>Connexions, inscriptions et récupérations par minute et par adresse IP.</summary>
    public int AuthRequestsPerMinute { get; set; } = 20;
}

[JsonSourceGenerationOptions(
    PropertyNamingPolicy = JsonKnownNamingPolicy.CamelCase,
    WriteIndented = true,
    ReadCommentHandling = JsonCommentHandling.Skip,
    AllowTrailingCommas = true)]
[JsonSerializable(typeof(ServerConfig))]
internal sealed partial class ConfigJson : JsonSerializerContext;
