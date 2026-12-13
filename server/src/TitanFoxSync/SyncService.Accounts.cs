using Microsoft.Data.Sqlite;

namespace TitanFoxSync;

// Comptes, connexions et appareils.
public sealed partial class SyncService
{
    /// <summary>Durée de validité d'une récupération par clé de secours.</summary>
    private static readonly long RecoveryWindow = (long)TimeSpan.FromMinutes(10).TotalMilliseconds;

    /// <summary>Délai minimal entre deux mises à jour de « dernière activité ».</summary>
    private static readonly long SeenThrottle = (long)TimeSpan.FromMinutes(1).TotalMilliseconds;

    public PreloginResponse Prelogin(PreloginRequest request)
    {
        var login = NormalizeLogin(request.Login);
        using var connection = db.Open();
        var account = FindAccountByLogin(connection, login);
        return account is null
            ? new PreloginResponse(new KdfParams(KdfAlgorithm, DefaultIterations, Secrets.FakeSalt(db.ServerSecret, login)))
            : new PreloginResponse(new KdfParams(account.KdfAlgorithm, account.KdfIterations, account.KdfSalt));
    }

    public async Task<SessionResponse> Register(RegisterRequest request)
    {
        if (config.Registration == "closed")
        {
            throw new ApiError(403, "registration_closed", "La création de compte est fermée sur ce serveur.");
        }
        var login = NormalizeLogin(request.Login);
        var kdf = CheckKdf(request.Kdf);
        var authKey = CheckKey(request.AuthKey, "Clé d'authentification");
        var wrappedKey = CheckWrapped(request.WrappedKey, "Clé maîtresse");
        var recovery = CheckRecovery(request.Recovery);
        var device = CheckDevice(request.Device);
        var inviteCode = Secrets.NormalizeCode(request.Invite);

        return await db.WriteAsync((connection, transaction) =>
        {
            var now = Secrets.Now();
            if (config.Limits.MaxAccounts > 0
                && connection.Scalar<long>("SELECT COUNT(*) FROM accounts", transaction) >= config.Limits.MaxAccounts)
            {
                throw new ApiError(403, "registration_closed", "Ce serveur a atteint son nombre maximal de comptes.");
            }
            if (config.Registration == "invite")
            {
                if (inviteCode.Length == 0)
                {
                    throw new ApiError(403, "invite_required", "Un code d'invitation est nécessaire pour créer un compte sur ce serveur.");
                }
                var invite = connection
                    .Query("SELECT code, expires, max_uses, uses FROM invites", transaction,
                        r => (Code: r.GetString(0), Expires: r.NullableLong(1), MaxUses: r.NullableLong(2), Uses: r.GetInt64(3)))
                    .FirstOrDefault(i => Secrets.NormalizeCode(i.Code) == inviteCode);
                if (invite.Code is null
                    || (invite.Expires is { } expires && expires < now)
                    || (invite.MaxUses is { } maxUses && invite.Uses >= maxUses))
                {
                    throw new ApiError(403, "invite_invalid", "Ce code d'invitation est invalide, expiré ou déjà utilisé.");
                }
                connection.Execute("UPDATE invites SET uses = uses + 1 WHERE code = $code", transaction, ("$code", invite.Code));
            }
            if (FindAccountByLogin(connection, login, transaction) is not null)
            {
                throw new ApiError(409, "login_taken", "Un compte existe déjà avec cet identifiant.");
            }

            var accountId = Secrets.NewId();
            var authSalt = Secrets.Random(16);
            var recoverySalt = Secrets.Random(16);
            connection.Execute(
                """
                INSERT INTO accounts (id, login, kdf_algorithm, kdf_iterations, kdf_salt, auth_salt, auth_hash, wrapped_key,
                                      recovery_salt, recovery_hash, recovery_wrapped_key, created, last_seen)
                VALUES ($id, $login, $algorithm, $iterations, $salt, $authSalt, $authHash, $wrapped,
                        $recoverySalt, $recoveryHash, $recoveryWrapped, $now, $now)
                """,
                transaction,
                ("$id", accountId),
                ("$login", login),
                ("$algorithm", kdf.Algorithm),
                ("$iterations", kdf.Iterations),
                ("$salt", kdf.Salt),
                ("$authSalt", authSalt),
                ("$authHash", Secrets.HashKey(authSalt, authKey)),
                ("$wrapped", wrappedKey),
                ("$recoverySalt", recoverySalt),
                ("$recoveryHash", Secrets.HashKey(recoverySalt, recovery.AuthKey!)),
                ("$recoveryWrapped", recovery.WrappedKey),
                ("$now", now));
            var (deviceId, token) = AddDevice(connection, transaction, accountId, device, now);
            return new SessionResponse(accountId, deviceId, token);
        });
    }

    public async Task<SessionResponse> Login(LoginRequest request)
    {
        var login = NormalizeLogin(request.Login);
        var authKey = CheckKey(request.AuthKey, "Clé d'authentification");
        var device = CheckDevice(request.Device);

        return await db.WriteAsync((connection, transaction) =>
        {
            var account = FindAccountByLogin(connection, login, transaction);
            if (account is null || !Secrets.Matches(account.AuthSalt, account.AuthHash, authKey))
            {
                throw ApiError.Unauthorized("Identifiant ou mot de passe incorrect.");
            }
            if (account.Disabled)
            {
                throw ApiError.Disabled();
            }
            var now = Secrets.Now();
            string deviceId;
            string token;
            var known = request.DeviceId is { } requested
                && connection.Scalar<long>(
                    "SELECT COUNT(*) FROM devices WHERE id = $id AND account_id = $account",
                    transaction,
                    ("$id", requested),
                    ("$account", account.Id)) > 0;
            if (known)
            {
                deviceId = request.DeviceId!;
                connection.Execute("DELETE FROM tokens WHERE device_id = $id", transaction, ("$id", deviceId));
                connection.Execute(
                    "UPDATE devices SET name = $name, platform = $platform, last_seen = $now WHERE id = $id",
                    transaction,
                    ("$id", deviceId),
                    ("$name", device.Name),
                    ("$platform", device.Platform),
                    ("$now", now));
                token = AddToken(connection, transaction, account.Id, deviceId, now);
            }
            else
            {
                var devices = connection.Scalar<long>(
                    "SELECT COUNT(*) FROM devices WHERE account_id = $account", transaction, ("$account", account.Id));
                if (devices >= config.Limits.MaxDevices)
                {
                    throw new ApiError(403, "too_many_devices",
                        $"Ce compte a déjà {devices} appareils connectés : déconnectez-en un depuis un autre appareil.");
                }
                (deviceId, token) = AddDevice(connection, transaction, account.Id, device, now);
            }
            connection.Execute("UPDATE accounts SET last_seen = $now WHERE id = $id", transaction, ("$id", account.Id), ("$now", now));
            return new SessionResponse(account.Id, deviceId, token, account.WrappedKey);
        });
    }

    /// <summary>Appareil désigné par un jeton, ou erreur 401/403.</summary>
    public async Task<Caller> Authenticate(string? token)
    {
        if (string.IsNullOrEmpty(token))
        {
            throw ApiError.Unauthorized();
        }
        var hash = Secrets.HashToken(token);
        var now = Secrets.Now();
        using var connection = db.Open();
        var row = connection.Query(
            """
            SELECT t.account_id, t.device_id, t.expires, a.disabled, d.last_seen
            FROM tokens t JOIN accounts a ON a.id = t.account_id JOIN devices d ON d.id = t.device_id
            WHERE t.hash = $hash
            """,
            r => (Account: r.GetString(0), Device: r.GetString(1), Expires: r.GetInt64(2), Disabled: r.GetInt64(3) != 0, LastSeen: r.GetInt64(4)),
            ("$hash", hash)).FirstOrDefault();
        if (row.Account is null || row.Expires < now)
        {
            throw ApiError.Unauthorized();
        }
        if (row.Disabled)
        {
            throw ApiError.Disabled();
        }
        if (now - row.LastSeen > SeenThrottle)
        {
            // Activité : l'appareil reste connecté tant qu'il sert.
            await db.WriteAsync((write, transaction) =>
            {
                write.Execute("UPDATE devices SET last_seen = $now WHERE id = $id", transaction, ("$id", row.Device), ("$now", now));
                write.Execute("UPDATE accounts SET last_seen = $now WHERE id = $id", transaction, ("$id", row.Account), ("$now", now));
                write.Execute(
                    "UPDATE tokens SET expires = $expires WHERE hash = $hash",
                    transaction,
                    ("$hash", hash),
                    ("$expires", now + (long)TimeSpan.FromDays(config.TokenDays).TotalMilliseconds));
            });
        }
        return new Caller(row.Account, row.Device);
    }

    public async Task Logout(Caller caller)
    {
        await db.WriteAsync((connection, transaction) =>
            connection.Execute("DELETE FROM devices WHERE id = $id", transaction, ("$id", caller.DeviceId)));
        live.SignOut(caller.AccountId, caller.DeviceId);
    }

    public async Task<RecoveryStartResponse> RecoveryStart(RecoveryStartRequest request)
    {
        var login = NormalizeLogin(request.Login);
        var key = CheckKey(request.RecoveryAuthKey, "Clé de secours");
        return await db.WriteAsync((connection, transaction) =>
        {
            var account = FindAccountByLogin(connection, login, transaction);
            if (account is null || !Secrets.Matches(account.RecoverySalt, account.RecoveryHash, key))
            {
                throw ApiError.Unauthorized("Identifiant ou clé de secours incorrects.");
            }
            if (account.Disabled)
            {
                throw ApiError.Disabled();
            }
            var token = Secrets.NewToken();
            connection.Execute(
                "INSERT INTO recovery_tokens (hash, account_id, expires) VALUES ($hash, $account, $expires)",
                transaction,
                ("$hash", Secrets.HashToken(token)),
                ("$account", account.Id),
                ("$expires", Secrets.Now() + RecoveryWindow));
            return new RecoveryStartResponse(account.RecoveryWrappedKey, token);
        });
    }

    public async Task<SessionResponse> RecoveryFinish(RecoveryFinishRequest request)
    {
        var kdf = CheckKdf(request.Kdf);
        var authKey = CheckKey(request.AuthKey, "Clé d'authentification");
        var wrappedKey = CheckWrapped(request.WrappedKey, "Clé maîtresse");
        var recovery = request.Recovery is null ? null : CheckRecovery(request.Recovery);
        var device = CheckDevice(request.Device);
        var hash = Secrets.HashToken(request.RecoveryToken ?? "");

        var (session, signedOut) = await db.WriteAsync((connection, transaction) =>
        {
            var now = Secrets.Now();
            var accountId = connection.Scalar<string?>(
                "SELECT account_id FROM recovery_tokens WHERE hash = $hash AND expires >= $now",
                transaction,
                ("$hash", hash),
                ("$now", now));
            if (accountId is null)
            {
                throw ApiError.Unauthorized("La récupération a expiré : recommencez avec votre clé de secours.");
            }
            connection.Execute("DELETE FROM recovery_tokens WHERE account_id = $account", transaction, ("$account", accountId));
            SetPassword(connection, transaction, accountId, kdf, authKey, wrappedKey);
            if (recovery is not null)
            {
                SetRecovery(connection, transaction, accountId, recovery);
            }
            // Mot de passe changé sans l'ancien : les autres appareils doivent se reconnecter.
            var previous = DeviceIds(connection, transaction, accountId);
            connection.Execute("DELETE FROM devices WHERE account_id = $account", transaction, ("$account", accountId));
            var (deviceId, token) = AddDevice(connection, transaction, accountId, device, now);
            return (new SessionResponse(accountId, deviceId, token), (Account: accountId, Devices: previous));
        });
        foreach (var deviceId in signedOut.Devices)
        {
            live.SignOut(signedOut.Account, deviceId);
        }
        return session;
    }

    public async Task<SessionResponse> Reset(ResetRequest request)
    {
        var login = NormalizeLogin(request.Login);
        var kdf = CheckKdf(request.Kdf);
        var authKey = CheckKey(request.AuthKey, "Clé d'authentification");
        var wrappedKey = CheckWrapped(request.WrappedKey, "Clé maîtresse");
        var recovery = CheckRecovery(request.Recovery);
        var device = CheckDevice(request.Device);
        var code = Secrets.HashCode(request.ResetCode ?? "");

        var (session, signedOut) = await db.WriteAsync((connection, transaction) =>
        {
            var now = Secrets.Now();
            var account = FindAccountByLogin(connection, login, transaction);
            if (account is null || account.ResetExpires is not { } expires || expires < now || !Secrets.Same(account.ResetHash, code))
            {
                throw ApiError.Unauthorized("Code de réinitialisation invalide ou expiré.");
            }
            if (account.Disabled)
            {
                throw ApiError.Disabled();
            }
            // Nouvelle clé maîtresse : les anciennes données sont illisibles, elles sont effacées.
            connection.Execute("DELETE FROM records WHERE account_id = $account", transaction, ("$account", account.Id));
            connection.Execute(
                "UPDATE accounts SET reset_hash = NULL, reset_expires = NULL, bytes = 0, purged_revision = revision WHERE id = $id",
                transaction,
                ("$id", account.Id));
            SetPassword(connection, transaction, account.Id, kdf, authKey, wrappedKey);
            SetRecovery(connection, transaction, account.Id, recovery);
            var previous = DeviceIds(connection, transaction, account.Id);
            connection.Execute("DELETE FROM devices WHERE account_id = $account", transaction, ("$account", account.Id));
            var (deviceId, token) = AddDevice(connection, transaction, account.Id, device, now);
            return (new SessionResponse(account.Id, deviceId, token), (Account: account.Id, Devices: previous));
        });
        foreach (var deviceId in signedOut.Devices)
        {
            live.SignOut(signedOut.Account, deviceId);
        }
        return session;
    }

    public async Task ChangePassword(Caller caller, PasswordChangeRequest request)
    {
        var current = CheckKey(request.CurrentAuthKey, "Clé d'authentification actuelle");
        var kdf = CheckKdf(request.Kdf);
        var authKey = CheckKey(request.AuthKey, "Clé d'authentification");
        var wrappedKey = CheckWrapped(request.WrappedKey, "Clé maîtresse");
        await db.WriteAsync((connection, transaction) =>
        {
            RequireAuthKey(connection, transaction, caller.AccountId, current);
            SetPassword(connection, transaction, caller.AccountId, kdf, authKey, wrappedKey);
        });
    }

    public async Task ChangeRecovery(Caller caller, RecoveryChangeRequest request)
    {
        var current = CheckKey(request.CurrentAuthKey, "Clé d'authentification actuelle");
        var recovery = CheckRecovery(request.Recovery);
        await db.WriteAsync((connection, transaction) =>
        {
            RequireAuthKey(connection, transaction, caller.AccountId, current);
            SetRecovery(connection, transaction, caller.AccountId, recovery);
        });
    }

    public async Task DeleteAccount(Caller caller, AccountDeleteRequest request)
    {
        var key = CheckKey(request.AuthKey, "Clé d'authentification");
        await db.WriteAsync((connection, transaction) =>
        {
            RequireAuthKey(connection, transaction, caller.AccountId, key);
            connection.Execute("DELETE FROM accounts WHERE id = $id", transaction, ("$id", caller.AccountId));
        });
        live.SignOut(caller.AccountId, null);
    }

    public AccountResponse Account(Caller caller)
    {
        using var connection = db.Open();
        var account = FindAccountById(connection, caller.AccountId) ?? throw ApiError.Unauthorized();
        var collections = connection.Query(
            """
            SELECT collection, SUM(deleted = 0), COALESCE(SUM(length(payload)), 0)
            FROM records WHERE account_id = $account GROUP BY collection ORDER BY collection
            """,
            r => new CollectionUsage(r.GetString(0), r.GetInt64(1), r.GetInt64(2)),
            ("$account", account.Id)).ToArray();
        var quota = (long)config.Limits.QuotaMegabytes * 1024 * 1024;
        return new AccountResponse(
            account.Id,
            account.Login,
            account.Created,
            new UsageInfo(account.Bytes, collections.Sum(c => c.Records), quota),
            collections);
    }

    public DeviceResponse[] Devices(Caller caller)
    {
        using var connection = db.Open();
        return connection.Query(
            "SELECT id, name, platform, created, last_seen FROM devices WHERE account_id = $account ORDER BY last_seen DESC",
            r => new DeviceResponse(r.GetString(0), r.GetString(1), r.GetString(2), r.GetInt64(3), r.GetInt64(4), r.GetString(0) == caller.DeviceId),
            ("$account", caller.AccountId)).ToArray();
    }

    public async Task RenameDevice(Caller caller, string deviceId, DeviceRename request)
    {
        var (name, _) = CheckDevice(new DeviceInfo(request.Name, null));
        var updated = await db.WriteAsync((connection, transaction) => connection.Execute(
            "UPDATE devices SET name = $name WHERE id = $id AND account_id = $account",
            transaction,
            ("$name", name),
            ("$id", deviceId),
            ("$account", caller.AccountId)));
        if (updated == 0)
        {
            throw ApiError.NotFound("Appareil introuvable.");
        }
    }

    public async Task DeleteDevice(Caller caller, string deviceId)
    {
        var deleted = await db.WriteAsync((connection, transaction) => connection.Execute(
            "DELETE FROM devices WHERE id = $id AND account_id = $account",
            transaction,
            ("$id", deviceId),
            ("$account", caller.AccountId)));
        if (deleted == 0)
        {
            throw ApiError.NotFound("Appareil introuvable.");
        }
        live.SignOut(caller.AccountId, deviceId);
    }

    private static void RequireAuthKey(SqliteConnection connection, SqliteTransaction transaction, string accountId, byte[] key)
    {
        var account = FindAccountById(connection, accountId, transaction) ?? throw ApiError.Unauthorized();
        if (!Secrets.Matches(account.AuthSalt, account.AuthHash, key))
        {
            throw new ApiError(403, "forbidden", "Mot de passe actuel incorrect.");
        }
    }

    private static void SetPassword(
        SqliteConnection connection,
        SqliteTransaction transaction,
        string accountId,
        KdfParams kdf,
        byte[] authKey,
        byte[] wrappedKey)
    {
        var salt = Secrets.Random(16);
        connection.Execute(
            """
            UPDATE accounts SET kdf_algorithm = $algorithm, kdf_iterations = $iterations, kdf_salt = $kdfSalt,
                                auth_salt = $salt, auth_hash = $hash, wrapped_key = $wrapped
            WHERE id = $id
            """,
            transaction,
            ("$algorithm", kdf.Algorithm),
            ("$iterations", kdf.Iterations),
            ("$kdfSalt", kdf.Salt),
            ("$salt", salt),
            ("$hash", Secrets.HashKey(salt, authKey)),
            ("$wrapped", wrappedKey),
            ("$id", accountId));
    }

    private static void SetRecovery(
        SqliteConnection connection,
        SqliteTransaction transaction,
        string accountId,
        RecoveryKeys recovery)
    {
        var salt = Secrets.Random(16);
        connection.Execute(
            "UPDATE accounts SET recovery_salt = $salt, recovery_hash = $hash, recovery_wrapped_key = $wrapped WHERE id = $id",
            transaction,
            ("$salt", salt),
            ("$hash", Secrets.HashKey(salt, recovery.AuthKey!)),
            ("$wrapped", recovery.WrappedKey),
            ("$id", accountId));
    }
}
