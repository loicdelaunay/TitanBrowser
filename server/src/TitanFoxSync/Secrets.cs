using System.Security.Cryptography;
using System.Text;

namespace TitanFoxSync;

/// <summary>
/// Aléas, empreintes et codes. Le serveur ne déchiffre jamais rien : il ne
/// fait que vérifier les clés d'authentification envoyées par le navigateur.
/// </summary>
public static class Secrets
{
    /// <summary>Alphabet Base32 de Crockford (sans I, L, O, U : pas de confusion à la lecture).</summary>
    private const string Crockford = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

    public static byte[] Random(int length) => RandomNumberGenerator.GetBytes(length);

    /// <summary>Identifiant opaque (comptes, appareils) : 16 octets en Base64 URL.</summary>
    public static string NewId() => Base64Url(Random(16));

    /// <summary>Jeton de connexion : 32 octets en Base64 URL.</summary>
    public static string NewToken() => Base64Url(Random(32));

    /// <summary>Empreinte d'un jeton, seule conservée en base.</summary>
    public static byte[] HashToken(string token) => SHA256.HashData(Encoding.UTF8.GetBytes(token));

    /// <summary>Empreinte d'une clé d'authentification, avec le sel du compte.</summary>
    public static byte[] HashKey(byte[] salt, byte[] key) => HMACSHA256.HashData(salt, key);

    /// <summary>Compare deux empreintes en temps constant.</summary>
    public static bool Same(byte[]? left, byte[]? right) =>
        left is not null && right is not null && CryptographicOperations.FixedTimeEquals(left, right);

    /// <summary>Vérifie une clé contre son empreinte salée.</summary>
    public static bool Matches(byte[]? salt, byte[]? hash, byte[]? key) =>
        salt is not null && hash is not null && key is not null && Same(HashKey(salt, key), hash);

    /// <summary>Sel factice mais stable pour un identifiant inconnu.</summary>
    public static byte[] FakeSalt(byte[] serverSecret, string login) =>
        HMACSHA256.HashData(serverSecret, Encoding.UTF8.GetBytes("prelogin\n" + login))[..16];

    /// <summary>Code lisible (invitation, réinitialisation) : groupes de caractères Crockford.</summary>
    public static string Code(int groups, int groupLength)
    {
        var builder = new StringBuilder();
        for (var group = 0; group < groups; group++)
        {
            if (group > 0)
            {
                builder.Append('-');
            }
            for (var i = 0; i < groupLength; i++)
            {
                builder.Append(Crockford[RandomNumberGenerator.GetInt32(Crockford.Length)]);
            }
        }
        return builder.ToString();
    }

    /// <summary>Forme canonique d'un code saisi : majuscules, sans espaces ni tirets, O→0, I/L→1.</summary>
    public static string NormalizeCode(string? code)
    {
        if (string.IsNullOrWhiteSpace(code))
        {
            return "";
        }
        var builder = new StringBuilder();
        foreach (var c in code.ToUpperInvariant())
        {
            switch (c)
            {
                case '-' or ' ':
                    continue;
                case 'O':
                    builder.Append('0');
                    break;
                case 'I' or 'L':
                    builder.Append('1');
                    break;
                default:
                    builder.Append(c);
                    break;
            }
        }
        return builder.ToString();
    }

    /// <summary>Empreinte d'un code de réinitialisation (forme canonique).</summary>
    public static byte[] HashCode(string code) => SHA256.HashData(Encoding.UTF8.GetBytes(NormalizeCode(code)));

    /// <summary>Empreinte du mot de passe d'administration : « pbkdf2-sha256$itérations$sel$empreinte ».</summary>
    public static string HashPassword(string password)
    {
        const int iterations = 310_000;
        var salt = Random(16);
        var hash = Rfc2898DeriveBytes.Pbkdf2(password, salt, iterations, HashAlgorithmName.SHA256, 32);
        return $"pbkdf2-sha256${iterations}${Convert.ToBase64String(salt)}${Convert.ToBase64String(hash)}";
    }

    /// <summary>Vérifie un mot de passe d'administration contre son empreinte.</summary>
    public static bool VerifyPassword(string password, string stored)
    {
        var parts = stored.Split('$');
        if (parts.Length != 4 || parts[0] != "pbkdf2-sha256" || !int.TryParse(parts[1], out var iterations) || iterations < 1)
        {
            return false;
        }
        try
        {
            var salt = Convert.FromBase64String(parts[2]);
            var expected = Convert.FromBase64String(parts[3]);
            var actual = Rfc2898DeriveBytes.Pbkdf2(password, salt, iterations, HashAlgorithmName.SHA256, expected.Length);
            return CryptographicOperations.FixedTimeEquals(actual, expected);
        }
        catch (FormatException)
        {
            return false;
        }
    }

    public static string Base64Url(byte[] bytes) =>
        Convert.ToBase64String(bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_');

    /// <summary>Heure actuelle en millisecondes Unix.</summary>
    public static long Now() => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
}
