namespace TitanFoxSync;

/// <summary>Compte tel que le voit l'administrateur (jamais le contenu).</summary>
public sealed record AccountSummary(
    string Id,
    string Login,
    long Created,
    long? LastSeen,
    bool Disabled,
    long Bytes,
    long Records,
    long Devices,
    bool ResetPending);

/// <summary>Code d'invitation.</summary>
public sealed record Invite(string Code, long Created, long? Expires, long? MaxUses, long Uses, string Note)
{
    public bool Usable(long now) => (Expires is null || Expires >= now) && (MaxUses is null || Uses < MaxUses);
}

// Administration (page web et commandes) et entretien.
public sealed partial class SyncService
{
    /// <summary>Durée de validité d'un code de réinitialisation.</summary>
    private static readonly TimeSpan ResetWindow = TimeSpan.FromHours(24);

    public List<AccountSummary> ListAccounts()
    {
        using var connection = db.Open();
        var now = Secrets.Now();
        return connection.Query(
            """
            SELECT a.id, a.login, a.created, a.last_seen, a.disabled, a.bytes,
                   (SELECT COUNT(*) FROM records r WHERE r.account_id = a.id AND r.deleted = 0),
                   (SELECT COUNT(*) FROM devices d WHERE d.account_id = a.id),
                   a.reset_expires
            FROM accounts a ORDER BY a.login
            """,
            r => new AccountSummary(
                r.GetString(0),
                r.GetString(1),
                r.GetInt64(2),
                r.NullableLong(3),
                r.GetInt64(4) != 0,
                r.GetInt64(5),
                r.GetInt64(6),
                r.GetInt64(7),
                r.NullableLong(8) is { } expires && expires >= now));
    }

    /// <summary>Compte désigné par son identifiant de connexion ou son id interne.</summary>
    public AccountSummary? FindAccount(string loginOrId)
    {
        var key = loginOrId.Trim();
        return ListAccounts().FirstOrDefault(a => a.Id == key || a.Login == key.ToLowerInvariant());
    }

    public async Task<bool> SetDisabled(string accountId, bool disabled)
    {
        var updated = await db.WriteAsync((connection, transaction) => connection.Execute(
            "UPDATE accounts SET disabled = $disabled WHERE id = $id", transaction, ("$disabled", disabled ? 1 : 0), ("$id", accountId)));
        if (disabled)
        {
            live.SignOut(accountId, null);
        }
        return updated > 0;
    }

    public async Task<bool> DeleteAccountAsAdmin(string accountId)
    {
        var deleted = await db.WriteAsync((connection, transaction) =>
            connection.Execute("DELETE FROM accounts WHERE id = $id", transaction, ("$id", accountId)));
        live.SignOut(accountId, null);
        return deleted > 0;
    }

    /// <summary>Code de réinitialisation à transmettre au propriétaire du compte (affiché une seule fois).</summary>
    public async Task<string?> CreateResetCode(string accountId)
    {
        var code = Secrets.Code(3, 4);
        var updated = await db.WriteAsync((connection, transaction) => connection.Execute(
            "UPDATE accounts SET reset_hash = $hash, reset_expires = $expires WHERE id = $id",
            transaction,
            ("$hash", Secrets.HashCode(code)),
            ("$expires", Secrets.Now() + (long)ResetWindow.TotalMilliseconds),
            ("$id", accountId)));
        return updated > 0 ? code : null;
    }

    public List<Invite> ListInvites()
    {
        using var connection = db.Open();
        return connection.Query(
            "SELECT code, created, expires, max_uses, uses, note FROM invites ORDER BY created DESC",
            r => new Invite(r.GetString(0), r.GetInt64(1), r.NullableLong(2), r.NullableLong(3), r.GetInt64(4), r.GetString(5)));
    }

    public async Task<Invite> CreateInvite(int? maxUses, int? days, string? note)
    {
        if (maxUses is < 1 || days is < 1)
        {
            throw ApiError.Invalid("Le nombre d'utilisations et la durée doivent être positifs.");
        }
        var now = Secrets.Now();
        var invite = new Invite(
            Secrets.Code(2, 5),
            now,
            days is { } d ? now + (long)TimeSpan.FromDays(d).TotalMilliseconds : null,
            maxUses,
            0,
            (note ?? "").Trim());
        await db.WriteAsync((connection, transaction) => connection.Execute(
            "INSERT INTO invites (code, created, expires, max_uses, uses, note) VALUES ($code, $created, $expires, $max, 0, $note)",
            transaction,
            ("$code", invite.Code),
            ("$created", invite.Created),
            ("$expires", invite.Expires),
            ("$max", invite.MaxUses),
            ("$note", invite.Note)));
        return invite;
    }

    public async Task<bool> DeleteInvite(string code)
    {
        var normalized = Secrets.NormalizeCode(code);
        var match = ListInvites().FirstOrDefault(i => Secrets.NormalizeCode(i.Code) == normalized);
        if (match is null)
        {
            return false;
        }
        await db.WriteAsync((connection, transaction) =>
            connection.Execute("DELETE FROM invites WHERE code = $code", transaction, ("$code", match.Code)));
        return true;
    }

    /// <summary>
    /// Premier démarrage en mode « invite » : crée un premier code pour que
    /// l'administrateur puisse inscrire son premier compte.
    /// </summary>
    public async Task<Invite?> EnsureFirstInvite()
    {
        if (config.Registration != "invite")
        {
            return null;
        }
        using (var connection = db.Open())
        {
            var hasAccounts = connection.Scalar<long>("SELECT COUNT(*) FROM accounts") > 0;
            var hasInvites = connection.Scalar<long>("SELECT COUNT(*) FROM invites") > 0;
            if (hasAccounts || hasInvites)
            {
                return null;
            }
        }
        return await CreateInvite(10, null, "Créé au premier démarrage");
    }

    /// <summary>
    /// Entretien périodique : suppressions trop anciennes, connexions et codes
    /// expirés. Un appareil dont la connexion a expiré disparaît du compte.
    /// </summary>
    public async Task Cleanup()
    {
        var now = Secrets.Now();
        var cutoff = now - (long)TimeSpan.FromDays(config.Limits.TombstoneDays).TotalMilliseconds;
        await db.WriteAsync((connection, transaction) =>
        {
            connection.Execute(
                """
                UPDATE accounts SET purged_revision = MAX(purged_revision, COALESCE(
                    (SELECT MAX(revision) FROM records r WHERE r.account_id = accounts.id AND r.deleted = 1 AND r.modified < $cutoff), 0))
                WHERE EXISTS (SELECT 1 FROM records r WHERE r.account_id = accounts.id AND r.deleted = 1 AND r.modified < $cutoff)
                """,
                transaction,
                ("$cutoff", cutoff));
            connection.Execute("DELETE FROM records WHERE deleted = 1 AND modified < $cutoff", transaction, ("$cutoff", cutoff));
            connection.Execute("DELETE FROM tokens WHERE expires < $now", transaction, ("$now", now));
            connection.Execute("DELETE FROM devices WHERE NOT EXISTS (SELECT 1 FROM tokens t WHERE t.device_id = devices.id)", transaction);
            connection.Execute("DELETE FROM recovery_tokens WHERE expires < $now", transaction, ("$now", now));
            connection.Execute("DELETE FROM admin_sessions WHERE expires < $now", transaction, ("$now", now));
            connection.Execute(
                "UPDATE accounts SET reset_hash = NULL, reset_expires = NULL WHERE reset_expires < $now", transaction, ("$now", now));
        });
    }
}

/// <summary>Lance l'entretien au démarrage puis toutes les heures.</summary>
public sealed class CleanupService(SyncService sync, ILogger<CleanupService> log) : BackgroundService
{
    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        using var timer = new PeriodicTimer(TimeSpan.FromHours(1));
        try
        {
            do
            {
                try
                {
                    await sync.Cleanup();
                }
                catch (Exception error) when (error is not OperationCanceledException)
                {
                    log.LogWarning(error, "Entretien de la base impossible");
                }
            }
            while (await timer.WaitForNextTickAsync(stoppingToken));
        }
        catch (OperationCanceledException)
        {
            // Arrêt du serveur (ou démarrage interrompu) : rien à signaler.
        }
    }
}
