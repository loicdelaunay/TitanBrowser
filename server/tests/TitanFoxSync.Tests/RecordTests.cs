using System.Net;
using System.Net.Http.Json;
using System.Net.WebSockets;
using System.Text.Json;
using Microsoft.AspNetCore.TestHost;

namespace TitanFoxSync.Tests;

public sealed class RecordTests
{
    [Fact]
    public async Task Records_are_read_back_in_revision_order_by_pages()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var writes = Enumerable.Range(0, 5).Select(i => new RecordWrite("history", $"id{i}", [(byte)i], null)).ToArray();
        var written = await server.Write(account.Token, writes);
        Assert.Equal(5, written.Revision);
        Assert.All(written.Results, r => Assert.Equal("ok", r.Status));

        var first = await server.Records(account.Token, 0, "&limit=2");
        Assert.True(first.More);
        Assert.Equal(["id0", "id1"], first.Records.Select(r => r.Id));
        var rest = await server.Records(account.Token, first.Revision, "&limit=10");
        Assert.False(rest.More);
        Assert.Equal(5, rest.Revision);
        Assert.Equal(["id2", "id3", "id4"], rest.Records.Select(r => r.Id));
        Assert.Equal(account.DeviceId, rest.Records[0].Device);

        // Filtre par collection, et lecture d'un seul enregistrement.
        await server.Write(account.Token, new RecordWrite("bookmarks", "b1", [9], null));
        var bookmarks = await server.Records(account.Token, 0, "&collection=bookmarks");
        Assert.Single(bookmarks.Records);
        var single = await server.Client(account.Token).GetFromJsonAsync("/api/v1/records/bookmarks/b1", AppJson.Default.RecordDto);
        Assert.Equal([9], single!.Payload);
        Assert.Equal(HttpStatusCode.NotFound, (await server.Client(account.Token).GetAsync("/api/v1/records/bookmarks/b2")).StatusCode);
    }

    [Fact]
    public async Task Deletions_are_kept_as_tombstones_then_purged()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        await server.Write(account.Token, new RecordWrite("history", "a", [1, 2, 3, 4], null), new RecordWrite("history", "b", [5], null));
        var deleted = await server.Write(account.Token, new RecordWrite("history", "a", null, null));
        var changes = await server.Records(account.Token, 2);
        var tombstone = Assert.Single(changes.Records);
        Assert.True(tombstone.Deleted);
        Assert.Null(tombstone.Payload);

        var usage = await server.Client(account.Token).GetFromJsonAsync("/api/v1/account", AppJson.Default.AccountResponse);
        Assert.Equal(1, usage!.Usage.Bytes);
        Assert.Equal(1, usage.Usage.Records);

        // Supprimer ce qui n'existe plus ne crée pas de révision.
        var again = await server.Write(account.Token, new RecordWrite("history", "a", null, null));
        Assert.Equal(deleted.Revision, again.Revision);

        // Après l'entretien, les suppressions anciennes disparaissent : un appareil en retard repart de zéro.
        server.Config.Limits.TombstoneDays = 1;
        using (var connection = server.App.Services.GetRequiredService<Database>().Open())
        {
            connection.Execute("UPDATE records SET modified = 0 WHERE deleted = 1");
        }
        await server.Sync.Cleanup();
        var stale = await server.Client(account.Token).GetAsync("/api/v1/records?since=1");
        Assert.Equal(HttpStatusCode.Gone, stale.StatusCode);
        Assert.Equal("resync_required", await Harness.ErrorCode(stale));
        Assert.Single((await server.Records(account.Token)).Records);
    }

    [Fact]
    public async Task If_revision_detects_concurrent_writes()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var created = await server.Write(account.Token, new RecordWrite("mirror", "main", [1], 0));
        Assert.Equal("ok", created.Results[0].Status);

        var conflict = await server.Write(account.Token, new RecordWrite("mirror", "main", [2], 0));
        Assert.Equal("conflict", conflict.Results[0].Status);
        Assert.Equal(created.Revision, conflict.Results[0].Revision);

        var updated = await server.Write(account.Token, new RecordWrite("mirror", "main", [3], created.Revision));
        Assert.Equal("ok", updated.Results[0].Status);
        var stale = await server.Write(account.Token, new RecordWrite("mirror", "main", [4], created.Revision));
        Assert.Equal("conflict", stale.Results[0].Status);
    }

    [Fact]
    public async Task Collections_can_be_wiped()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        await server.Write(account.Token, new RecordWrite("history", "a", [1], null), new RecordWrite("history", "b", [2], null),
            new RecordWrite("tabs", "t", [3], null));
        var wiped = await server.Client(account.Token).DeleteAsync("/api/v1/collections/history");
        var revision = (await Harness.Read(wiped, AppJson.Default.RevisionResponse)).Revision;
        Assert.Equal(5, revision);
        var page = await server.Records(account.Token, 3);
        Assert.All(page.Records, r => Assert.True(r.Deleted));
        Assert.Equal(2, page.Records.Length);
    }

    [Fact]
    public async Task Limits_are_enforced()
    {
        await using var server = await Harness.Start(config =>
        {
            config.Limits.MaxRecordKilobytes = 1;
            config.Limits.QuotaMegabytes = 1;
        });
        var account = await server.Register();
        var client = server.Client(account.Token);

        var tooLarge = await client.PostAsync("/api/v1/records",
            Harness.Json(new WriteRequest([new RecordWrite("history", "a", new byte[2048], null)]), AppJson.Default.WriteRequest));
        Assert.Equal(HttpStatusCode.RequestEntityTooLarge, tooLarge.StatusCode);
        Assert.Equal("too_large", await Harness.ErrorCode(tooLarge));

        var badName = await client.PostAsync("/api/v1/records",
            Harness.Json(new WriteRequest([new RecordWrite("Historique!", "a", [1], null)]), AppJson.Default.WriteRequest));
        Assert.Equal("invalid_request", await Harness.ErrorCode(badName));

        // 1 Mo de quota : 1 100 enregistrements de 1 Ko le dépassent, le lot entier est refusé.
        var batch = Enumerable.Range(0, 1000).Select(i => new RecordWrite("history", $"r{i}", new byte[1000], null)).ToArray();
        Assert.Equal("ok", (await server.Write(account.Token, batch)).Results[^1].Status);
        var over = Enumerable.Range(1000, 100).Select(i => new RecordWrite("history", $"r{i}", new byte[1000], null)).ToArray();
        var full = await client.PostAsync("/api/v1/records", Harness.Json(new WriteRequest(over), AppJson.Default.WriteRequest));
        Assert.Equal(HttpStatusCode.InsufficientStorage, full.StatusCode);
        Assert.Equal("quota_exceeded", await Harness.ErrorCode(full));
        Assert.Equal(1000, (await server.Records(account.Token, 0, "&limit=1000")).Records.Length);
    }

    [Fact]
    public async Task Live_connections_hear_about_changes_and_sign_outs()
    {
        await using var server = await Harness.Start();
        var account = await server.Register();
        var laptop = await server.Login(account);

        var client = server.App.GetTestServer().CreateWebSocketClient();
        client.ConfigureRequest = request => request.Headers.Authorization = $"Bearer {laptop.Token}";
        using var socket = await client.ConnectAsync(new Uri("ws://localhost/api/v1/live"), CancellationToken.None);

        var hello = await Receive(socket);
        Assert.Equal("hello", hello.Type);
        Assert.Equal(0, hello.Revision);

        await server.Write(account.Token, new RecordWrite("tabs", account.DeviceId, [1], null));
        var changed = await Receive(socket);
        Assert.Equal("changed", changed.Type);
        Assert.Equal(1, changed.Revision);
        Assert.Equal(account.DeviceId, changed.Device);

        await server.Client(account.Token).DeleteAsync($"/api/v1/devices/{laptop.DeviceId}");
        Assert.Equal("signedOut", (await Receive(socket)).Type);
    }

    [Fact]
    public async Task Live_requires_a_valid_token()
    {
        await using var server = await Harness.Start();
        var client = server.App.GetTestServer().CreateWebSocketClient();
        client.ConfigureRequest = request => request.Headers.Authorization = "Bearer faux";
        await Assert.ThrowsAnyAsync<Exception>(() => client.ConnectAsync(new Uri("ws://localhost/api/v1/live"), CancellationToken.None));
    }

    private static async Task<LiveMessage> Receive(WebSocket socket)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        var buffer = new byte[4096];
        var result = await socket.ReceiveAsync(buffer, timeout.Token);
        return JsonSerializer.Deserialize(buffer.AsSpan(0, result.Count), AppJson.Default.LiveMessage)!;
    }
}
