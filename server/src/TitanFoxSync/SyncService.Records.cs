using Microsoft.Data.Sqlite;
using System.Text.RegularExpressions;

namespace TitanFoxSync;

// Enregistrements chiffrés : lecture par révision, écriture par lots.
public sealed partial class SyncService
{
    private const int DefaultPage = 500;
    private const int MaxPage = 1000;
    private const int MaxBatch = 1000;

    [GeneratedRegex("^[a-z0-9_-]{1,32}$")]
    private static partial Regex CollectionPattern();

    [GeneratedRegex("^[A-Za-z0-9_-]{1,64}$")]
    private static partial Regex IdPattern();

    private static string CheckCollection(string? collection) =>
        collection is not null && CollectionPattern().IsMatch(collection)
            ? collection
            : throw ApiError.Invalid("Nom de collection invalide : [a-z0-9_-], 32 caractères au plus.");

    private static string CheckId(string? id) =>
        id is not null && IdPattern().IsMatch(id)
            ? id
            : throw ApiError.Invalid("Identifiant d'enregistrement invalide : [A-Za-z0-9_-], 64 caractères au plus.");

    private static RecordDto ReadRecord(SqliteDataReader r) => new(
        r.GetString(0),
        r.GetString(1),
        r.GetInt64(2),
        r.GetInt64(3),
        r.GetInt64(4) != 0,
        r.Bytes(5),
        r.IsDBNull(6) ? null : r.GetString(6));

    private const string RecordColumns = "collection, id, revision, modified, deleted, payload, device_id";

    public RecordsPage Records(Caller caller, long? since, int? limit, IReadOnlyCollection<string> collections)
    {
        var from = since ?? 0;
        if (from < 0)
        {
            throw ApiError.Invalid("« since » doit être positif.");
        }
        var size = limit ?? DefaultPage;
        if (size is < 1 or > MaxPage)
        {
            throw ApiError.Invalid($"« limit » doit être compris entre 1 et {MaxPage}.");
        }
        var names = collections.Select(CheckCollection).Distinct().ToArray();

        using var connection = db.Open();
        var account = connection
            .Query("SELECT revision, purged_revision FROM accounts WHERE id = $id",
                r => (Revision: r.GetInt64(0), Purged: r.GetInt64(1)), ("$id", caller.AccountId))
            .FirstOrDefault();
        if (from > 0 && from < account.Purged)
        {
            throw new ApiError(410, "resync_required",
                "Des suppressions trop anciennes ont été effacées : une synchronisation complète est nécessaire.");
        }
        var filter = names.Length == 0
            ? ""
            : " AND collection IN (" + string.Join(", ", names.Select((_, i) => "$c" + i)) + ")";
        var parameters = new List<(string, object?)> { ("$account", caller.AccountId), ("$since", from), ("$limit", size + 1) };
        parameters.AddRange(names.Select((name, i) => ("$c" + i, (object?)name)));
        var records = connection.Query(
            $"SELECT {RecordColumns} FROM records WHERE account_id = $account AND revision > $since{filter} ORDER BY revision LIMIT $limit",
            ReadRecord,
            [.. parameters]);
        var more = records.Count > size;
        if (more)
        {
            records.RemoveAt(records.Count - 1);
        }
        return new RecordsPage([.. records], more ? records[^1].Revision : account.Revision, more);
    }

    public RecordDto Record(Caller caller, string collection, string id)
    {
        CheckCollection(collection);
        CheckId(id);
        using var connection = db.Open();
        return connection.Query(
                $"SELECT {RecordColumns} FROM records WHERE account_id = $account AND collection = $collection AND id = $id",
                ReadRecord,
                ("$account", caller.AccountId),
                ("$collection", collection),
                ("$id", id))
            .FirstOrDefault() ?? throw ApiError.NotFound("Enregistrement introuvable.");
    }

    public async Task<WriteResponse> Write(Caller caller, WriteRequest request)
    {
        var writes = request.Records ?? [];
        if (writes.Length is 0 or > MaxBatch)
        {
            throw ApiError.Invalid($"Un lot contient de 1 à {MaxBatch} enregistrements.");
        }
        var maxBytes = config.Limits.MaxRecordKilobytes * 1024;
        foreach (var write in writes)
        {
            CheckCollection(write.Collection);
            CheckId(write.Id);
            if (write.Payload is { } payload && payload.Length > maxBytes)
            {
                throw new ApiError(413, "too_large",
                    $"Un enregistrement dépasse la taille permise par le serveur ({config.Limits.MaxRecordKilobytes} Ko).");
            }
            if (write.IfRevision is < 0)
            {
                throw ApiError.Invalid("« ifRevision » doit être positif.");
            }
        }
        var quota = (long)config.Limits.QuotaMegabytes * 1024 * 1024;

        var (response, before) = await db.WriteAsync((connection, transaction) =>
        {
            var account = connection
                .Query("SELECT revision, bytes FROM accounts WHERE id = $id", transaction,
                    r => (Revision: r.GetInt64(0), Bytes: r.GetInt64(1)), ("$id", caller.AccountId))
                .First();
            var revision = account.Revision;
            var bytes = account.Bytes;
            var now = Secrets.Now();
            var results = new List<WriteResult>(writes.Length);
            foreach (var write in writes)
            {
                var existing = connection
                    .Query("SELECT revision, deleted, COALESCE(length(payload), 0) FROM records WHERE account_id = $account AND collection = $collection AND id = $id",
                        transaction,
                        r => (Revision: r.GetInt64(0), Deleted: r.GetInt64(1) != 0, Size: r.GetInt64(2)),
                        ("$account", caller.AccountId),
                        ("$collection", write.Collection),
                        ("$id", write.Id))
                    .Select(row => ((long Revision, bool Deleted, long Size)?)row)
                    .FirstOrDefault();
                var current = existing is { Deleted: false } row ? row : ((long Revision, bool Deleted, long Size)?)null;
                if (write.IfRevision is { } expected && expected != (current?.Revision ?? 0) && expected != (existing?.Revision ?? -1))
                {
                    results.Add(new WriteResult(write.Collection!, write.Id!, current?.Revision ?? 0, "conflict"));
                    continue;
                }
                if (write.Payload is null)
                {
                    if (current is null)
                    {
                        results.Add(new WriteResult(write.Collection!, write.Id!, existing?.Revision ?? 0, "ok"));
                        continue;
                    }
                    revision++;
                    bytes -= current.Value.Size;
                    connection.Execute(
                        """
                        UPDATE records SET revision = $revision, modified = $now, deleted = 1, payload = NULL, device_id = $device
                        WHERE account_id = $account AND collection = $collection AND id = $id
                        """,
                        transaction,
                        ("$revision", revision),
                        ("$now", now),
                        ("$device", caller.DeviceId),
                        ("$account", caller.AccountId),
                        ("$collection", write.Collection),
                        ("$id", write.Id));
                }
                else
                {
                    revision++;
                    bytes += write.Payload.Length - (current?.Size ?? 0);
                    connection.Execute(
                        """
                        INSERT INTO records (account_id, collection, id, revision, modified, deleted, payload, device_id)
                        VALUES ($account, $collection, $id, $revision, $now, 0, $payload, $device)
                        ON CONFLICT (account_id, collection, id) DO UPDATE SET
                            revision = excluded.revision, modified = excluded.modified, deleted = 0,
                            payload = excluded.payload, device_id = excluded.device_id
                        """,
                        transaction,
                        ("$account", caller.AccountId),
                        ("$collection", write.Collection),
                        ("$id", write.Id),
                        ("$revision", revision),
                        ("$now", now),
                        ("$payload", write.Payload),
                        ("$device", caller.DeviceId));
                }
                results.Add(new WriteResult(write.Collection!, write.Id!, revision, "ok"));
            }
            // Un lot qui fait grossir un compte déjà plein est refusé en entier.
            if (quota > 0 && bytes > quota && bytes > account.Bytes)
            {
                throw new ApiError(507, "quota_exceeded",
                    $"L'espace de ce compte sur le serveur est plein ({config.Limits.QuotaMegabytes} Mo).");
            }
            connection.Execute(
                "UPDATE accounts SET revision = $revision, bytes = $bytes WHERE id = $id",
                transaction,
                ("$revision", revision),
                ("$bytes", Math.Max(0, bytes)),
                ("$id", caller.AccountId));
            return (new WriteResponse(revision, [.. results]), account.Revision);
        });
        if (response.Revision > before)
        {
            live.Notify(caller.AccountId, response.Revision, caller.DeviceId);
        }
        return response;
    }

    public async Task<RevisionResponse> DeleteCollection(Caller caller, string collection)
    {
        CheckCollection(collection);
        var (revision, before) = await db.WriteAsync((connection, transaction) =>
        {
            var account = connection
                .Query("SELECT revision, bytes FROM accounts WHERE id = $id", transaction,
                    r => (Revision: r.GetInt64(0), Bytes: r.GetInt64(1)), ("$id", caller.AccountId))
                .First();
            var ids = connection.Query(
                "SELECT id, COALESCE(length(payload), 0) FROM records WHERE account_id = $account AND collection = $collection AND deleted = 0 ORDER BY id",
                transaction,
                r => (Id: r.GetString(0), Size: r.GetInt64(1)),
                ("$account", caller.AccountId),
                ("$collection", collection));
            var revision = account.Revision;
            var now = Secrets.Now();
            foreach (var (id, _) in ids)
            {
                revision++;
                connection.Execute(
                    """
                    UPDATE records SET revision = $revision, modified = $now, deleted = 1, payload = NULL, device_id = $device
                    WHERE account_id = $account AND collection = $collection AND id = $id
                    """,
                    transaction,
                    ("$revision", revision),
                    ("$now", now),
                    ("$device", caller.DeviceId),
                    ("$account", caller.AccountId),
                    ("$collection", collection),
                    ("$id", id));
            }
            connection.Execute(
                "UPDATE accounts SET revision = $revision, bytes = $bytes WHERE id = $id",
                transaction,
                ("$revision", revision),
                ("$bytes", Math.Max(0, account.Bytes - ids.Sum(i => i.Size))),
                ("$id", caller.AccountId));
            return (revision, account.Revision);
        });
        if (revision > before)
        {
            live.Notify(caller.AccountId, revision, caller.DeviceId);
        }
        return new RevisionResponse(revision);
    }
}
