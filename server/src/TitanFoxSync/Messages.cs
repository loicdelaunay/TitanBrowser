using System.Text.Json;
using System.Text.Json.Serialization;

namespace TitanFoxSync;

// Messages de l'API (voir PROTOCOLE.md). Les octets voyagent en Base64 ; les
// champs des requêtes sont facultatifs ici et vérifiés par le serveur, pour
// répondre par une erreur claire plutôt que par un rejet muet.

public sealed record KdfParams(string? Algorithm, int Iterations, byte[]? Salt);

public sealed record DeviceInfo(string? Name, string? Platform);

public sealed record RecoveryKeys(byte[]? AuthKey, byte[]? WrappedKey);

/// <summary><c>Optimize</c> : l'optimisation réseau est disponible (PROTOCOLE.md, § 7).</summary>
public sealed record InfoResponse(string Name, string Version, int Protocol, string Registration, bool Optimize);

/// <summary>Ressource à télécharger et à réduire pour un appareil mal connecté.</summary>
public sealed record OptimizeRequest(
    string? Url,
    string? Kind,
    string? UserAgent,
    string? AcceptLanguage,
    string? Referer,
    string? Origin,
    int? Quality,
    int? MaxWidth);

/// <summary>En-tête d'une réponse optimisée, avant son contenu.</summary>
public sealed record OptimizedHead(int Status, string[][] Headers, long OriginalSize, string? Location);

public sealed record PreloginRequest(string? Login);

public sealed record PreloginResponse(KdfParams Kdf);

public sealed record RegisterRequest(
    string? Login,
    string? Invite,
    KdfParams? Kdf,
    byte[]? AuthKey,
    byte[]? WrappedKey,
    RecoveryKeys? Recovery,
    DeviceInfo? Device);

public sealed record LoginRequest(string? Login, byte[]? AuthKey, DeviceInfo? Device, string? DeviceId);

public sealed record SessionResponse(
    string AccountId,
    string DeviceId,
    string Token,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] byte[]? WrappedKey = null);

public sealed record RecoveryStartRequest(string? Login, byte[]? RecoveryAuthKey);

public sealed record RecoveryStartResponse(byte[] RecoveryWrappedKey, string RecoveryToken);

public sealed record RecoveryFinishRequest(
    string? RecoveryToken,
    KdfParams? Kdf,
    byte[]? AuthKey,
    byte[]? WrappedKey,
    RecoveryKeys? Recovery,
    DeviceInfo? Device);

public sealed record ResetRequest(
    string? Login,
    string? ResetCode,
    KdfParams? Kdf,
    byte[]? AuthKey,
    byte[]? WrappedKey,
    RecoveryKeys? Recovery,
    DeviceInfo? Device);

public sealed record PasswordChangeRequest(byte[]? CurrentAuthKey, KdfParams? Kdf, byte[]? AuthKey, byte[]? WrappedKey);

public sealed record RecoveryChangeRequest(byte[]? CurrentAuthKey, RecoveryKeys? Recovery);

public sealed record AccountDeleteRequest(byte[]? AuthKey);

public sealed record UsageInfo(long Bytes, long Records, long QuotaBytes);

public sealed record CollectionUsage(string Name, long Records, long Bytes);

public sealed record AccountResponse(string AccountId, string Login, long Created, UsageInfo Usage, CollectionUsage[] Collections);

public sealed record DeviceResponse(string Id, string Name, string Platform, long Created, long LastSeen, bool Current);

public sealed record DeviceRename(string? Name);

public sealed record RecordDto(string Collection, string Id, long Revision, long Modified, bool Deleted, byte[]? Payload, string? Device);

public sealed record RecordsPage(RecordDto[] Records, long Revision, bool More);

public sealed record RecordWrite(string? Collection, string? Id, byte[]? Payload, long? IfRevision);

public sealed record WriteRequest(RecordWrite[]? Records);

public sealed record WriteResult(string Collection, string Id, long Revision, string Status);

public sealed record WriteResponse(long Revision, WriteResult[] Results);

public sealed record RevisionResponse(long Revision);

public sealed record ErrorResponse(string Error, string Message);

public sealed record LiveMessage(
    string Type,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] long? Revision = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Device = null);

[JsonSourceGenerationOptions(JsonSerializerDefaults.Web)]
[JsonSerializable(typeof(InfoResponse))]
[JsonSerializable(typeof(OptimizeRequest))]
[JsonSerializable(typeof(OptimizedHead))]
[JsonSerializable(typeof(PreloginRequest))]
[JsonSerializable(typeof(PreloginResponse))]
[JsonSerializable(typeof(RegisterRequest))]
[JsonSerializable(typeof(LoginRequest))]
[JsonSerializable(typeof(SessionResponse))]
[JsonSerializable(typeof(RecoveryStartRequest))]
[JsonSerializable(typeof(RecoveryStartResponse))]
[JsonSerializable(typeof(RecoveryFinishRequest))]
[JsonSerializable(typeof(ResetRequest))]
[JsonSerializable(typeof(PasswordChangeRequest))]
[JsonSerializable(typeof(RecoveryChangeRequest))]
[JsonSerializable(typeof(AccountDeleteRequest))]
[JsonSerializable(typeof(AccountResponse))]
[JsonSerializable(typeof(DeviceResponse[]))]
[JsonSerializable(typeof(DeviceRename))]
[JsonSerializable(typeof(RecordDto))]
[JsonSerializable(typeof(RecordsPage))]
[JsonSerializable(typeof(WriteRequest))]
[JsonSerializable(typeof(WriteResponse))]
[JsonSerializable(typeof(RevisionResponse))]
[JsonSerializable(typeof(ErrorResponse))]
[JsonSerializable(typeof(LiveMessage))]
internal sealed partial class AppJson : JsonSerializerContext;
