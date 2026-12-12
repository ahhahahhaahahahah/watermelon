using Watermelon.CoreClient;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Owns the connection to the core and exposes typed operations.
///
/// The service keeps the last snapshot and raises events on the UI thread. It
/// reconnects when the core restarts and asks for a fresh snapshot afterwards.
/// </summary>
public sealed class CoreHostService : IAsyncDisposable
{
    private readonly CoreHost _host = new();
    private CoreConnection? _client;

    public event Action<Event>? EventReceived;

    public event Action<SnapshotDto>? SnapshotReceived;

    public event Action<string>? StatusChanged;

    public SnapshotDto? Snapshot { get; private set; }

    public string DataDirectory => _host.DataDirectory;

    public async Task ConnectAsync(CancellationToken cancellationToken)
    {
        StatusChanged?.Invoke("connecting");
        _client = await _host.ConnectAsync(cancellationToken).ConfigureAwait(false);
        _client.EventReceived += OnEvent;
        _client.Disconnected += OnDisconnected;
        StatusChanged?.Invoke("connected");
        await RefreshSnapshotAsync(cancellationToken).ConfigureAwait(false);
    }

    private void OnEvent(Event value)
    {
        if (value.KindCase == Event.KindOneofCase.ShuttingDown)
        {
            StatusChanged?.Invoke("disconnected");
            return;
        }
        EventReceived?.Invoke(value);
    }

    private void OnDisconnected(string reason)
    {
        StatusChanged?.Invoke("disconnected");
    }

    public async Task<SnapshotDto> RefreshSnapshotAsync(CancellationToken cancellationToken)
    {
        var response = Responses.EnsureSuccess(
            await Client.CallAsync(Requests.Snapshot(), cancellationToken).ConfigureAwait(false));
        var snapshot = response.Snapshot;
        Snapshot = snapshot;
        SnapshotReceived?.Invoke(snapshot);
        return snapshot;
    }

    public Task<Response> CallAsync(Request request, CancellationToken cancellationToken)
    {
        return Client.CallAsync(request, cancellationToken);
    }

    private CoreConnection Client => _client
        ?? throw new InvalidOperationException("core is not connected");

    public async ValueTask DisposeAsync()
    {
        if (_client is not null)
        {
            _client.EventReceived -= OnEvent;
            _client.Disconnected -= OnDisconnected;
        }
        await _host.DisposeAsync().ConfigureAwait(false);
        _client = null;
    }
}
