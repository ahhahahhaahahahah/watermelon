using Watermelon.CoreClient;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Owns the connection to the core and exposes typed operations.
///
/// The service keeps the last snapshot and reconnects when the core restarts. A
/// successful reconnection requests a fresh snapshot, so events missed while the
/// connection was down are recovered without a permanent status indicator in the
/// shell.
/// </summary>
public sealed class CoreHostService : IAsyncDisposable
{
    private static readonly TimeSpan ReconnectDelay = TimeSpan.FromSeconds(2);

    private readonly CoreHost _host = new();
    private readonly CancellationTokenSource _lifetime = new();
    private CoreConnection? _client;
    private CancellationTokenSource? _reconnect;
    private bool _disposed;
    private bool _shuttingDown;

    public event Action<Event>? EventReceived;

    public event Action<SnapshotDto>? SnapshotReceived;

    /// <summary>True after a successful connection, false when it is lost.</summary>
    public event Action<bool>? ConnectionChanged;

    public string DataDirectory => _host.DataDirectory;

    public async Task ConnectAsync(CancellationToken cancellationToken)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(
            cancellationToken,
            _lifetime.Token);
        try
        {
            await ConnectCoreAsync(linked.Token);
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch (Exception)
        {
            if (_shuttingDown)
            {
                throw;
            }
            // The first connection can fail while the core is still starting.
            // The reconnect loop takes over so the shell recovers without a
            // restart.
            ConnectionChanged?.Invoke(false);
            _ = ScheduleReconnectAsync();
            throw;
        }
    }

    private async Task ConnectCoreAsync(CancellationToken cancellationToken)
    {
        // Drop the old subscription before a new connection is stored. Otherwise
        // a stale client would keep raising events into the same window.
        var previous = DetachClient();
        var client = previous is null
            ? await _host.ConnectAsync(cancellationToken).ConfigureAwait(false)
            : await _host.ReconnectAsync(cancellationToken).ConfigureAwait(false);
        if (previous is not null)
        {
            await previous.DisposeAsync().ConfigureAwait(false);
        }
        client.EventReceived += OnEvent;
        client.Disconnected += OnDisconnected;
        _client = client;
        await RefreshSnapshotAsync(cancellationToken).ConfigureAwait(false);
        ConnectionChanged?.Invoke(true);
    }

    /// <summary>Raised when the core stops so an installer can replace files.</summary>
    public event Action? ShutdownRequested;

    private void OnEvent(Event value)
    {
        // The core drops progress first when a client falls behind. The warning
        // asks for a fresh snapshot, which is the only way to recover the state
        // that was missed without reconnecting the pipe.
        if (value.KindCase == Event.KindOneofCase.Warning
            && value.Warning.Code == "core.resync_required")
        {
            _ = RefreshAfterResyncAsync();
            return;
        }
        if (value.KindCase == Event.KindOneofCase.ShuttingDown)
        {
            if (value.ShuttingDown.ForUpdate)
            {
                // The installer is about to replace the files. The core never
                // comes back from this shutdown, so the reconnect loop must not
                // start a second daemon while the first one is closing.
                _shuttingDown = true;
                ShutdownRequested?.Invoke();
                return;
            }
            OnDisconnected("the core is shutting down");
            return;
        }
        EventReceived?.Invoke(value);
    }

    private void OnDisconnected(string reason)
    {
        ConnectionChanged?.Invoke(false);
        if (_shuttingDown)
        {
            return;
        }
        _ = ScheduleReconnectAsync();
    }

    /// <summary>
    /// Reconnects after a lost connection.
    ///
    /// The core may still be restarting, so every attempt is independent: the
    /// host either finds the pipe or starts a new daemon, and a failed attempt
    /// waits for the next one. Only one reconnect loop exists at a time.
    /// </summary>
    private async Task ScheduleReconnectAsync()
    {
        if (_disposed || _shuttingDown)
        {
            return;
        }
        _reconnect?.Cancel();
        var reconnect = CancellationTokenSource.CreateLinkedTokenSource(_lifetime.Token);
        _reconnect = reconnect;
        try
        {
            while (!reconnect.IsCancellationRequested)
            {
                await Task.Delay(ReconnectDelay, reconnect.Token).ConfigureAwait(false);
                var previous = DetachClient();
                if (previous is not null)
                {
                    await previous.DisposeAsync().ConfigureAwait(false);
                }
                try
                {
                    await _host.ReconnectAsync(reconnect.Token).ConfigureAwait(false);
                    await ConnectCoreAsync(reconnect.Token).ConfigureAwait(false);
                    return;
                }
                catch (OperationCanceledException)
                {
                    return;
                }
                catch (Exception)
                {
                    // The core is still starting; the next attempt runs after
                    // the delay.
                }
            }
        }
        catch (OperationCanceledException)
        {
        }
    }

    private async Task RefreshAfterResyncAsync()
    {
        try
        {
            await RefreshSnapshotAsync(_lifetime.Token).ConfigureAwait(false);
        }
        catch (Exception)
        {
            // A snapshot can fail while the core is restarting. The reconnect
            // loop requests a fresh one as soon as the pipe is back.
        }
    }

    private CoreConnection? DetachClient()
    {
        var client = _client;
        if (client is null)
        {
            return null;
        }
        client.EventReceived -= OnEvent;
        client.Disconnected -= OnDisconnected;
        _client = null;
        return client;
    }

    public async Task<SnapshotDto> RefreshSnapshotAsync(CancellationToken cancellationToken)
    {
        var response = Responses.EnsureSuccess(
            await Client.CallAsync(Requests.Snapshot(), cancellationToken).ConfigureAwait(false));
        var snapshot = response.Snapshot;
        SnapshotReceived?.Invoke(snapshot);
        return snapshot;
    }

    public Task<Response> CallAsync(Request request, CancellationToken cancellationToken)
    {
        return Client.CallAsync(request, cancellationToken);
    }

    /// <summary>
    /// Confirms that the window loaded its data after an application update.
    ///
    /// The core keeps the restart marker until this request, so the overlay
    /// stays until cookies, settings and downloads are back from the database.
    /// A failure is not fatal: the caller reports it and the marker is cleared
    /// on the next successful start.
    /// </summary>
    public async Task<UpdateStatusDto?> ReadyAsync(CancellationToken cancellationToken)
    {
        var response = Responses.EnsureSuccess(
            await Client.CallAsync(Requests.UpdateReady(), cancellationToken).ConfigureAwait(false));
        return response.KindCase == Response.KindOneofCase.UpdateStatus
            ? response.UpdateStatus
            : null;
    }

    private CoreConnection Client => _client
        ?? throw new InvalidOperationException("core is not connected");

    /// <summary>
    /// Stops the core and suppresses reconnection.
    ///
    /// Quitting is the one case where a lost connection is expected: the core
    /// is going away on purpose. The flag is set before the request so a
    /// disconnect event cannot start a second daemon while the first one is
    /// still closing.
    /// </summary>
    public async Task ShutdownAsync()
    {
        if (_disposed)
        {
            return;
        }
        _shuttingDown = true;
        _reconnect?.Cancel();
        await _host.ShutdownAsync(CancellationToken.None).ConfigureAwait(false);
        var previous = DetachClient();
        if (previous is not null)
        {
            await previous.DisposeAsync().ConfigureAwait(false);
        }
    }

    public async ValueTask DisposeAsync()
    {
        _disposed = true;
        _lifetime.Cancel();
        _reconnect?.Cancel();
        _reconnect?.Dispose();
        var previous = DetachClient();
        if (previous is not null)
        {
            await previous.DisposeAsync().ConfigureAwait(false);
        }
        await _host.DisposeAsync().ConfigureAwait(false);
        _lifetime.Dispose();
    }
}
