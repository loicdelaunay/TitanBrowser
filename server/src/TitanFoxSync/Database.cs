using Microsoft.Data.Sqlite;

namespace TitanFoxSync;

/// <summary>
/// Base SQLite du serveur (mode WAL). Les écritures passent une à une par
/// <see cref="WriteAsync{T}"/> ; les lectures sont libres.
/// </summary>
public sealed class Database
{
    private const int SchemaVersion = 1;

    private readonly string connectionString;
    private readonly SemaphoreSlim writer = new(1, 1);

    public Database(string path)
    {
        var directory = Path.GetDirectoryName(path);
        if (!string.IsNullOrEmpty(directory))
        {
            Directory.CreateDirectory(directory);
        }
        connectionString = new SqliteConnectionStringBuilder
        {
            DataSource = path,
            Mode = SqliteOpenMode.ReadWriteCreate,
            Pooling = true,
            DefaultTimeout = 30,
        }.ToString();
        Migrate();
        ServerSecret = LoadServerSecret();
    }

    /// <summary>Secret propre à ce serveur (sels factices de <c>prelogin</c>).</summary>
    public byte[] ServerSecret { get; }

    public SqliteConnection Open()
    {
        var connection = new SqliteConnection(connectionString);
        connection.Open();
        connection.Execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 10000;");
        return connection;
    }

    /// <summary>Écriture transactionnelle, une à la fois dans ce processus.</summary>
    public async Task<T> WriteAsync<T>(Func<SqliteConnection, SqliteTransaction, T> work)
    {
        await writer.WaitAsync();
        try
        {
            using var connection = Open();
            using var transaction = connection.BeginTransaction();
            var result = work(connection, transaction);
            transaction.Commit();
            return result;
        }
        finally
        {
            writer.Release();
        }
    }

    public Task WriteAsync(Action<SqliteConnection, SqliteTransaction> work) =>
        WriteAsync<bool>((connection, transaction) =>
        {
            work(connection, transaction);
            return true;
        });

    private void Migrate()
    {
        using var connection = Open();
        connection.Execute("PRAGMA journal_mode = WAL;");
        var version = connection.Scalar<long>("PRAGMA user_version;");
        if (version > SchemaVersion)
        {
            throw new InvalidOperationException(
                $"La base a été créée par une version plus récente du serveur (schéma {version}).");
        }
        if (version < 1)
        {
            connection.Execute(
                """
                BEGIN;
                CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);
                CREATE TABLE accounts (
                    id TEXT PRIMARY KEY,
                    login TEXT NOT NULL UNIQUE,
                    kdf_algorithm TEXT NOT NULL,
                    kdf_iterations INTEGER NOT NULL,
                    kdf_salt BLOB NOT NULL,
                    auth_salt BLOB NOT NULL,
                    auth_hash BLOB NOT NULL,
                    wrapped_key BLOB NOT NULL,
                    recovery_salt BLOB NOT NULL,
                    recovery_hash BLOB NOT NULL,
                    recovery_wrapped_key BLOB NOT NULL,
                    reset_hash BLOB,
                    reset_expires INTEGER,
                    revision INTEGER NOT NULL DEFAULT 0,
                    purged_revision INTEGER NOT NULL DEFAULT 0,
                    bytes INTEGER NOT NULL DEFAULT 0,
                    disabled INTEGER NOT NULL DEFAULT 0,
                    created INTEGER NOT NULL,
                    last_seen INTEGER
                );
                CREATE TABLE devices (
                    id TEXT PRIMARY KEY,
                    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                    name TEXT NOT NULL,
                    platform TEXT NOT NULL DEFAULT '',
                    created INTEGER NOT NULL,
                    last_seen INTEGER NOT NULL
                );
                CREATE INDEX devices_account ON devices(account_id);
                CREATE TABLE tokens (
                    hash BLOB PRIMARY KEY,
                    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                    created INTEGER NOT NULL,
                    expires INTEGER NOT NULL
                );
                CREATE INDEX tokens_device ON tokens(device_id);
                CREATE TABLE records (
                    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                    collection TEXT NOT NULL,
                    id TEXT NOT NULL,
                    revision INTEGER NOT NULL,
                    modified INTEGER NOT NULL,
                    deleted INTEGER NOT NULL DEFAULT 0,
                    payload BLOB,
                    device_id TEXT,
                    PRIMARY KEY (account_id, collection, id)
                ) WITHOUT ROWID;
                CREATE INDEX records_revision ON records(account_id, revision);
                CREATE TABLE invites (
                    code TEXT PRIMARY KEY,
                    created INTEGER NOT NULL,
                    expires INTEGER,
                    max_uses INTEGER,
                    uses INTEGER NOT NULL DEFAULT 0,
                    note TEXT NOT NULL DEFAULT ''
                );
                CREATE TABLE recovery_tokens (
                    hash BLOB PRIMARY KEY,
                    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                    expires INTEGER NOT NULL
                );
                CREATE TABLE admin_sessions (
                    hash BLOB PRIMARY KEY,
                    csrf TEXT NOT NULL,
                    expires INTEGER NOT NULL
                );
                PRAGMA user_version = 1;
                COMMIT;
                """);
        }
    }

    private byte[] LoadServerSecret()
    {
        using var connection = Open();
        var existing = connection.Scalar<byte[]?>("SELECT value FROM meta WHERE key = 'server_secret'");
        if (existing is { Length: 32 })
        {
            return existing;
        }
        var secret = Secrets.Random(32);
        connection.Execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('server_secret', $value)", ("$value", secret));
        return secret;
    }
}

/// <summary>Raccourcis pour les requêtes paramétrées.</summary>
public static class SqliteExtensions
{
    public static SqliteCommand Command(
        this SqliteConnection connection,
        string sql,
        SqliteTransaction? transaction,
        params (string Name, object? Value)[] parameters)
    {
        var command = connection.CreateCommand();
        command.CommandText = sql;
        command.Transaction = transaction;
        foreach (var (name, value) in parameters)
        {
            command.Parameters.AddWithValue(name, value ?? DBNull.Value);
        }
        return command;
    }

    public static int Execute(this SqliteConnection connection, string sql, params (string Name, object? Value)[] parameters) =>
        connection.Execute(sql, null, parameters);

    public static int Execute(
        this SqliteConnection connection,
        string sql,
        SqliteTransaction? transaction,
        params (string Name, object? Value)[] parameters)
    {
        using var command = connection.Command(sql, transaction, parameters);
        return command.ExecuteNonQuery();
    }

    public static T Scalar<T>(this SqliteConnection connection, string sql, params (string Name, object? Value)[] parameters) =>
        connection.Scalar<T>(sql, null, parameters);

    public static T Scalar<T>(
        this SqliteConnection connection,
        string sql,
        SqliteTransaction? transaction,
        params (string Name, object? Value)[] parameters)
    {
        using var command = connection.Command(sql, transaction, parameters);
        var value = command.ExecuteScalar();
        if (value is null or DBNull)
        {
            return default!;
        }
        return value is T typed ? typed : (T)Convert.ChangeType(value, Nullable.GetUnderlyingType(typeof(T)) ?? typeof(T));
    }

    public static List<T> Query<T>(
        this SqliteConnection connection,
        string sql,
        Func<SqliteDataReader, T> map,
        params (string Name, object? Value)[] parameters) =>
        connection.Query(sql, null, map, parameters);

    public static List<T> Query<T>(
        this SqliteConnection connection,
        string sql,
        SqliteTransaction? transaction,
        Func<SqliteDataReader, T> map,
        params (string Name, object? Value)[] parameters)
    {
        using var command = connection.Command(sql, transaction, parameters);
        using var reader = command.ExecuteReader();
        var rows = new List<T>();
        while (reader.Read())
        {
            rows.Add(map(reader));
        }
        return rows;
    }

    public static byte[]? Bytes(this SqliteDataReader reader, int ordinal) =>
        reader.IsDBNull(ordinal) ? null : (byte[])reader.GetValue(ordinal);

    public static long? NullableLong(this SqliteDataReader reader, int ordinal) =>
        reader.IsDBNull(ordinal) ? null : reader.GetInt64(ordinal);
}
