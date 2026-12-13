namespace TitanFoxSync;

/// <summary>
/// Erreur rendue au navigateur : code HTTP, code stable (voir PROTOCOLE.md) et
/// message en français.
/// </summary>
public sealed class ApiError(int status, string code, string message) : Exception(message)
{
    public int Status { get; } = status;

    public string Code { get; } = code;

    public static ApiError Invalid(string message) => new(400, "invalid_request", message);

    public static ApiError Unauthorized(string message = "Connexion requise ou expirée.") =>
        new(401, "unauthorized", message);

    public static ApiError NotFound(string message) => new(404, "not_found", message);

    public static ApiError Disabled() =>
        new(403, "account_disabled", "Ce compte a été désactivé par l'administrateur du serveur.");
}

/// <summary>Appareil connecté qui fait la requête.</summary>
public sealed record Caller(string AccountId, string DeviceId)
{
    private const string Key = "titanfox-sync.caller";

    public static Caller Of(HttpContext context) =>
        context.Items[Key] as Caller ?? throw ApiError.Unauthorized();

    public void AttachTo(HttpContext context) => context.Items[Key] = this;
}
