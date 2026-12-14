using Avalonia.Threading;
using Watermelon.CoreClient;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Sends settings patches for one page.
///
/// Patches are serialized and only the newest answer is applied: a slow response
/// to an older patch must not overwrite a value the user changed afterwards. A
/// rejected patch reloads the stored state, so a control never keeps a value the
/// core refused. The writer is shared by the settings page and the parameters
/// card, which keeps the ordering and error rules in one place.
/// </summary>
public sealed class SettingsWriter : IDisposable
{
    private readonly CoreHostService _host;
    private readonly Action<SettingsDto> _apply;
    private readonly Action<Exception> _report;
    private readonly Func<Task> _reload;
    private readonly SemaphoreSlim _persist = new(1, 1);
    private int _version;
    private bool _disposed;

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
        if (_disposed)
        {
            return false;
        }
        var version = Interlocked.Increment(ref _version);
        var acquired = false;
        try
        {
            await _persist.WaitAsync();
            acquired = true;
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                    Requests.SettingsPatch(patch, proxyPassword, clearProxyPassword),
                    CancellationToken.None));
            if (version == _version && response.KindCase == Response.KindOneofCase.Settings)
            {
                await Dispatcher.UIThread.InvokeAsync(() => _apply(response.Settings));
            }
            return true;
        }
        catch (Exception error)
        {
            await Dispatcher.UIThread.InvokeAsync(() => _report(error));
            await _reload();
            return false;
        }
        finally
        {
            if (acquired && !_disposed)
            {
                _persist.Release();
            }
        }
    }

    public void Dispose()
    {
        _disposed = true;
        _persist.Dispose();
    }
}
