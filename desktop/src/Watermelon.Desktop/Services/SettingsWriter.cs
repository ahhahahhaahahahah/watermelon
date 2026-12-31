using Avalonia.Threading;
using Watermelon.CoreClient;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Sends settings patches for one page.
///
/// Patches are serialized and only the newest answer is applied: a slow response
/// to an older patch must not overwrite a value the user changed afterwards. The
/// write generation is taken after the lock is acquired, so it follows the real
/// execution order rather than the order in which the calls arrived. A rejected
/// patch reloads the stored state, so a control never keeps a value the core
/// refused. The writer is shared by the settings page and the parameters card,
/// which keeps the ordering and error rules in one place.
/// </summary>
public sealed class SettingsWriter : IDisposable
{
    private readonly CoreHostService _host;
    private readonly Action<SettingsDto> _apply;
    private readonly Action<Exception> _report;
    private readonly Func<Task> _reload;
    private readonly SemaphoreSlim _persist = new(1, 1);
    private int _version;
    private int _disposed;

    public SettingsWriter(
        CoreHostService host,
        Action<SettingsDto> apply,
        Action<Exception> report,
        Func<Task> reload)
    {
        _host = host;
        _apply = apply;
        _report = report;
        _reload = reload;
    }

    /// <summary>Sends a patch and applies the returned snapshot.</summary>
    public async Task<bool> SaveAsync(
        SettingsPatch patch,
        string proxyPassword = "",
        bool clearProxyPassword = false)
    {
        if (Volatile.Read(ref _disposed) != 0)
        {
            return false;
        }
        var acquired = false;
        var version = 0;
        try
        {
            await _persist.WaitAsync();
            acquired = true;
            if (Volatile.Read(ref _disposed) != 0)
            {
                return false;
            }
            // The generation follows the execution order. A patch that waits
            // behind another one must be the newest only when it actually runs.
            version = Interlocked.Increment(ref _version);
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                    Requests.SettingsPatch(patch, proxyPassword, clearProxyPassword),
                    CancellationToken.None));
            if (Volatile.Read(ref _disposed) == 0
                && version == Volatile.Read(ref _version)
                && response.KindCase == Response.KindOneofCase.Settings)
            {
                await Dispatcher.UIThread.InvokeAsync(() => _apply(response.Settings));
            }
            return true;
        }
        catch (ObjectDisposedException)
        {
            return false;
        }
        catch (Exception error)
        {
            // A stale failure must not reload the page over a newer patch that
            // is already waiting for its turn.
            if (Volatile.Read(ref _disposed) == 0
                && version != 0
                && version == Volatile.Read(ref _version))
            {
                await Dispatcher.UIThread.InvokeAsync(() => _report(error));
                await _reload();
            }
            return false;
        }
        finally
        {
            if (acquired && Volatile.Read(ref _disposed) == 0)
            {
                _persist.Release();
            }
        }
    }

    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0)
        {
            return;
        }
        _persist.Dispose();
    }
}
