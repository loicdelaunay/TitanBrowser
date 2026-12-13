using System.Collections.Concurrent;
using System.Net.WebSockets;
using System.Text.Json;
using System.Threading.Channels;

namespace TitanFoxSync;

/// <summary>
/// Connexions WebSocket des appareils : chaque écriture d'un compte est
/// signalée à ses appareils connectés, qui relisent alors les changements.
/// </summary>
public sealed class LiveHub(ILogger<LiveHub> log, IHostApplicationLifetime lifetime)
{
    private sealed class Connection(string accountId, string deviceId)
    {
        public string AccountId { get; } = accountId;

        public string DeviceId { get; } = deviceId;

        /// <summary>Messages à envoyer, dans l'ordre ; un seul envoi à la fois.</summary>
        public Channel<LiveMessage> Outbox { get; } = Channel.CreateBounded<LiveMessage>(
            new BoundedChannelOptions(64) { FullMode = BoundedChannelFullMode.DropOldest, SingleReader = true });
    }

    private readonly ConcurrentDictionary<Guid, Connection> connections = new();

    /// <summary>Nombre d'appareils connectés en temps réel.</summary>
    public int Count => connections.Count;

    /// <summary>Signale un changement à tous les appareils du compte.</summary>
    public void Notify(string accountId, long revision, string originDevice)
    {
        foreach (var connection in connections.Values.Where(c => c.AccountId == accountId))
        {
            connection.Outbox.Writer.TryWrite(new LiveMessage("changed", revision, originDevice));
        }
    }

    /// <summary>Déconnecte un appareil (ou tous ceux du compte si <paramref name="deviceId"/> est nul).</summary>
    public void SignOut(string accountId, string? deviceId)
    {
        foreach (var connection in connections.Values.Where(c => c.AccountId == accountId && (deviceId is null || c.DeviceId == deviceId)))
        {
            connection.Outbox.Writer.TryWrite(new LiveMessage("signedOut"));
            connection.Outbox.Writer.TryComplete();
        }
    }

    /// <summary>Accepte la connexion WebSocket et la sert jusqu'à sa fermeture.</summary>
    public async Task Serve(HttpContext context, Caller caller, long revision)
    {
        using var socket = await context.WebSockets.AcceptWebSocketAsync();
        var connection = new Connection(caller.AccountId, caller.DeviceId);
        var id = Guid.NewGuid();
        connections[id] = connection;
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(context.RequestAborted, lifetime.ApplicationStopping);
        try
        {
            connection.Outbox.Writer.TryWrite(new LiveMessage("hello", revision));
            var sending = Send(socket, connection, stop.Token);
            var receiving = Receive(socket, stop.Token);
            await Task.WhenAny(sending, receiving);
            await stop.CancelAsync();
            if (socket.State is WebSocketState.Open or WebSocketState.CloseReceived)
            {
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(2));
                await socket.CloseOutputAsync(WebSocketCloseStatus.NormalClosure, "fin", timeout.Token);
            }
        }
        catch (Exception error) when (error is WebSocketException or OperationCanceledException)
        {
            log.LogDebug("Connexion temps réel interrompue : {Message}", error.Message);
        }
        finally
        {
            connections.TryRemove(id, out _);
        }
    }

    private static async Task Send(WebSocket socket, Connection connection, CancellationToken token)
    {
        await foreach (var message in connection.Outbox.Reader.ReadAllAsync(token))
        {
            var bytes = JsonSerializer.SerializeToUtf8Bytes(message, AppJson.Default.LiveMessage);
            await socket.SendAsync(bytes, WebSocketMessageType.Text, true, token);
            if (message.Type == "signedOut")
            {
                return;
            }
        }
    }

    /// <summary>Le navigateur n'envoie rien : on attend seulement la fermeture.</summary>
    private static async Task Receive(WebSocket socket, CancellationToken token)
    {
        var buffer = new byte[1024];
        while (socket.State == WebSocketState.Open)
        {
            var result = await socket.ReceiveAsync(buffer, token);
            if (result.MessageType == WebSocketMessageType.Close)
            {
                return;
            }
        }
    }
}
