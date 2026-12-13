using System.Diagnostics;

namespace Watermelon.CoreClient;

/// <summary>
/// Starts the core when it is not running and returns a connected client.
///
/// The desktop application is a client: it never owns the queue or the database.
/// The daemon is started as a sidecar from the application directory.
/// </summary>
public sealed class CoreHost : IAsyncDisposable
{
    private readonly string _dataDirectory;
    private readonly string _pipeName;
    private Process? _daemon;
    private CoreConnection? _client;

    public CoreHost(string? dataDirectory = null)
    {
        _dataDirectory = dataDirectory ?? DefaultDataDirectory();
        _pipeName = PipeNames.ForDataDirectory(_dataDirectory);
    }

    public string DataDirectory => _dataDirectory;

    /// <summary>Connects to a running core or starts one and waits for the pipe.</summary>
    public async Task<CoreConnection> ConnectAsync(CancellationToken cancellationToken)
    {
        if (_client is not null)
        {
            return _client;
        }

        var connected = await TryConnectAsync(cancellationToken).ConfigureAwait(false);
        if (connected is null)
        {
            StartDaemon();
            for (var attempt = 0; attempt < 100 && connected is null; attempt++)
            {
                await Task.Delay(100, cancellationToken).ConfigureAwait(false);
                connected = await TryConnectAsync(cancellationToken).ConfigureAwait(false);
            }
        }

        _client = connected ?? throw new InvalidOperationException(
            "the core did not start; check the log in the data directory");
        return _client;
    }

    /// <summary>
    /// Drops the current connection and connects again, starting the daemon when
    /// it is no longer running.
    /// </summary>
    public async Task<CoreConnection> ReconnectAsync(CancellationToken cancellationToken)
    {
        if (_client is not null)
        {
            await _client.DisposeAsync().ConfigureAwait(false);
            _client = null;
        }
        _daemon?.Dispose();
        _daemon = null;
        return await ConnectAsync(cancellationToken).ConfigureAwait(false);
    }

    private async Task<CoreConnection?> TryConnectAsync(CancellationToken cancellationToken)
    {
        try
        {
            return await CoreConnection.ConnectAsync(_pipeName, cancellationToken).ConfigureAwait(false);
        }
        catch (Exception)
        {
            return null;
        }
    }

    private void StartDaemon()
    {
        var executable = Path.Combine(AppContext.BaseDirectory, "watermelon-daemon.exe");
        if (!File.Exists(executable))
        {
            throw new FileNotFoundException(
                "watermelon-daemon.exe is missing next to the application", executable);
        }

        var startInfo = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
        };
        startInfo.ArgumentList.Add("--data-dir");
        startInfo.ArgumentList.Add(_dataDirectory);
        _daemon = Process.Start(startInfo);
    }

    public static string DefaultDataDirectory()
    {
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        return Path.Combine(local, "Watermelon");
    }

    public async ValueTask DisposeAsync()
    {
        if (_client is not null)
        {
            await _client.DisposeAsync().ConfigureAwait(false);
            _client = null;
        }
        _daemon?.Dispose();
        _daemon = null;
    }
}
