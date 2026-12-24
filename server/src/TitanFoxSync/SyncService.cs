using System.Reflection;
using System.Text.RegularExpressions;
using Microsoft.Data.Sqlite;

namespace TitanFoxSync;

/// <summary>
/// Le service de synchronisation : comptes, appareils et enregistrements
/// (PROTOCOLE.md). Partagé par l'API, la page d'administration et les
/// commandes en ligne.
/// </summary>
public sealed partial class SyncService(Database db, ServerConfig config, LiveHub live)
{
    /// <summary>Version du protocole (PROTOCOLE.md).</summary>
    public const int Protocol = 1;

    private const string KdfAlgorithm = "pbkdf2-sha256";
    private const int DefaultIterations = 600_000;
    private const int MinIterations = 100_000;
    private const int MaxIterations = 10_000_000;

    /// <summary>Version du serveur (celle de TitanFox à la publication).</summary>
    public static string Version { get; } =
        typeof(SyncService).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion
            .Split('+')[0] is { Length: > 0 } version && version != "0.0.0-dev"
            ? version
            : "dev";

    public ServerConfig Config => config;

    public InfoResponse Info() => new(config.Name, Version, Protocol, config.Registration, config.OptimizeEnabled);

    // --- Vérifications des requêtes ------------------------------------------

    /// <summary>Identifiant canonique : sans espaces autour, en minuscules.</summary>
    public static string NormalizeLogin(string? login)
    {
        var normalized = (login ?? "").Trim().ToLowerInvariant();
        if (normalized.Length is < 3 or > 254 || normalized.Any(char.IsControl))
        {
            throw ApiError.Invalid("L'identifiant doit faire de 3 à 254 caractères.");
        }
        return normalized;
    }

    private static KdfParams CheckKdf(KdfParams? kdf)
    {
        if (kdf is null || kdf.Algorithm != KdfAlgorithm)
        {
            throw ApiError.Invalid("Dérivation de clé attendue : pbkdf2-sha256.");
        }
        if (kdf.Iterations is < MinIterations or > MaxIterations)
        {
            throw ApiError.Invalid($"Nombre d'itérations attendu entre {MinIterations} et {MaxIterations}.");
        }
        if (kdf.Salt is not { Length: >= 16 and <= 64 })
        {
            throw ApiError.Invalid("Le sel doit faire de 16 à 64 octets.");
        }
        return kdf;
    }

    private static byte[] CheckKey(byte[]? key, string what) =>
        key is { Length: 32 } ? key : throw ApiError.Invalid($"{what} : 32 octets attendus.");

    /// <summary>Clé maîtresse scellée (AES-GCM : nonce, 32 octets chiffrés, étiquette).</summary>
    private static byte[] CheckWrapped(byte[]? wrapped, string what) =>
        wrapped is { Length: >= 60 and <= 512 } ? wrapped : throw ApiError.Invalid($"{what} : clé scellée invalide.");

    private static RecoveryKeys CheckRecovery(RecoveryKeys? recovery)
    {
        if (recovery is null)
        {
            throw ApiError.Invalid("Clé de secours manquante.");
        }
        CheckKey(recovery.AuthKey, "Clé de secours");
        CheckWrapped(recovery.WrappedKey, "Clé de secours");
        return recovery;
    }

    private static (string Name, string Platform) CheckDevice(DeviceInfo? device)
    {
        var name = (device?.Name ?? "").Trim();
        if (name.Length == 0)
        {
            name = "Appareil";
        }
        if (name.Length > 64 || name.Any(char.IsControl))
        {
            throw ApiError.Invalid("Le nom de l'appareil doit faire au plus 64 caractères.");
        }
        var platform = (device?.Platform ?? "").Trim().ToLowerInvariant();
        if (platform.Length > 32 || !PlatformPattern().IsMatch(platform))
        {
            throw ApiError.Invalid("Plateforme d'appareil invalide.");
        }
        return (name, platform);
    }

    [GeneratedRegex("^[a-z0-9_-]*$")]
    private static partial Regex PlatformPattern();

    // --- Lectures communes ---------------------------------------------------

    private sealed record AccountRow(
        string Id,
        string Login,
        string KdfAlgorithm,
        int KdfIterations,
        byte[] KdfSalt,
        byte[] AuthSalt,
        byte[] AuthHash,
        byte[] WrappedKey,
        byte[] RecoverySalt,
        byte[] RecoveryHash,
        byte[] RecoveryWrappedKey,
        byte[]? ResetHash,
        long? ResetExpires,
        long Revision,
        long PurgedRevision,
        long Bytes,
        bool Disabled,
        long Created);

    private const string AccountColumns =
        "id, login, kdf_algorithm, kdf_iterations, kdf_salt, auth_salt, auth_hash, wrapped_key, recovery_salt, " +
        "recovery_hash, recovery_wrapped_key, reset_hash, reset_expires, revision, purged_revision, bytes, disabled, created";

    private static AccountRow ReadAccount(SqliteDataReader r) => new(
        r.GetString(0),
        r.GetString(1),
        r.GetString(2),
        r.GetInt32(3),
        r.Bytes(4)!,
        r.Bytes(5)!,
        r.Bytes(6)!,
        r.Bytes(7)!,
        r.Bytes(8)!,
        r.Bytes(9)!,
        r.Bytes(10)!,
        r.Bytes(11),
        r.NullableLong(12),
        r.GetInt64(13),
        r.GetInt64(14),
        r.GetInt64(15),
        r.GetInt64(16) != 0,
        r.GetInt64(17));

    private static AccountRow? FindAccountByLogin(SqliteConnection connection, string login, SqliteTransaction? transaction = null) =>
        connection.Query($"SELECT {AccountColumns} FROM accounts WHERE login = $login", transaction, ReadAccount, ("$login", login))
            .FirstOrDefault();

    private static AccountRow? FindAccountById(SqliteConnection connection, string id, SqliteTransaction? transaction = null) =>
        connection.Query($"SELECT {AccountColumns} FROM accounts WHERE id = $id", transaction, ReadAccount, ("$id", id))
            .FirstOrDefault();

    /// <summary>Nouvel appareil et son jeton de connexion.</summary>
    private (string DeviceId, string Token) AddDevice(
        SqliteConnection connection,
        SqliteTransaction transaction,
        string accountId,
        (string Name, string Platform) device,
        long now)
    {
        var deviceId = Secrets.NewId();
        connection.Execute(
            "INSERT INTO devices (id, account_id, name, platform, created, last_seen) VALUES ($id, $account, $name, $platform, $now, $now)",
            transaction,
            ("$id", deviceId),
            ("$account", accountId),
            ("$name", device.Name),
            ("$platform", device.Platform),
            ("$now", now));
        return (deviceId, AddToken(connection, transaction, accountId, deviceId, now));
    }

    private string AddToken(SqliteConnection connection, SqliteTransaction transaction, string accountId, string deviceId, long now)
    {
        var token = Secrets.NewToken();
        connection.Execute(
            "INSERT INTO tokens (hash, account_id, device_id, created, expires) VALUES ($hash, $account, $device, $now, $expires)",
            transaction,
            ("$hash", Secrets.HashToken(token)),
            ("$account", accountId),
            ("$device", deviceId),
            ("$now", now),
            ("$expires", now + TimeSpan.FromDays(config.TokenDays).Ticks / TimeSpan.TicksPerMillisecond));
        return token;
    }

    private static List<string> DeviceIds(SqliteConnection connection, SqliteTransaction? transaction, string accountId) =>
        connection.Query("SELECT id FROM devices WHERE account_id = $account", transaction, r => r.GetString(0), ("$account", accountId));
}
