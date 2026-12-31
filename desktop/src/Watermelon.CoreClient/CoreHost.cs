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
        using (var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken))
        {
            deadline.CancelAfter(TimeSpan.FromSeconds(25));
            var token = deadline.Token;
            for (var attempt = 0; connected is null && attempt < 300; attempt++)
            {
                if (token.IsCancellationRequested)
                {
                    break;
                }
                // The sidecar can exit without ever serving the pipe: another core
                // may still hold the data directory while it shuts down. It is
                // started again while the pipe stays silent, so a quick relaunch
                // after a quit does not end in a missing core.
                if (_daemon is null || _daemon.HasExited)
                {
                    _daemon?.Dispose();
                    _daemon = null;
                    StartDaemon();
                }
                try
                {
                    await Task.Delay(100, token).ConfigureAwait(false);
                }
                catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
                {
                    break;
                }
                connected = await TryConnectAsync(token).ConfigureAwait(false);
            }
        }
        if (connected is null)
        {
            cancellationToken.ThrowIfCancellationRequested();
            throw new InvalidOperationException(
                "the core did not start; check the log in the data directory");
        }
        _client = connected;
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
        // Keep the handle of a core that is still running. Disposing it would
        // lose the only reference the quit path has for waiting on the process.
        if (_daemon is { HasExited: true })
        {
            _daemon.Dispose();
            _daemon = null;
        }
        return await ConnectAsync(cancellationToken).ConfigureAwait(false);
    }

    private async Task<CoreConnection?> TryConnectAsync(CancellationToken cancellationToken)
    {
        try
        {
            // A single local pipe attempt must not block for the full five
            // second timeout: the caller retries while the core starts.
            using var attempt = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            attempt.CancelAfter(TimeSpan.FromMilliseconds(800));
            return await CoreConnection.ConnectAsync(_pipeName, attempt.Token).ConfigureAwait(false);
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

    /// <summary>
    /// Stops the core and waits until it releases the data directory.
    ///
    /// The request is the graceful path: the core pauses active jobs, closes
    /// the database and exits. The process handle is waited on because a client
    /// that starts again while the core still owns the database lock would
    /// fail. A core that does not answer is terminated, so quitting the
    /// application always leaves the machine in a clean state.
    /// </summary>
    public async Task ShutdownAsync(CancellationToken cancellationToken)
    {
        if (_client is not null)
        {
            try
            {
                await _client
                    .CallAsync(Requests.Shutdown(pauseActive: true), cancellationToken)
                    .ConfigureAwait(false);
            }
            catch (Exception)
            {
                // The core closes the pipe as soon as it accepts the request, so
                // a missing response is expected. The process exit below is the
                // real confirmation.
            }
            await _client.DisposeAsync().ConfigureAwait(false);
            _client = null;
        }

        var daemon = _daemon;
        _daemon = null;
        if (daemon is null)
        {
            return;
        }
        using (daemon)
        {
            try
            {
                using var timeout =
                    CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
                timeout.CancelAfter(TimeSpan.FromSeconds(30));
                await daemon.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                // A core that ignores the request must not keep the application
                // alive: the exit is the contract, not the request.
                try
                {
                    daemon.Kill(entireProcessTree: true);
                }
                catch (Exception)
                {
                }
            }
        }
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
