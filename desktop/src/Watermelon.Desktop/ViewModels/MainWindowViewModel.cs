using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Shell view model: page switching, connection banner, update overlay and
/// event routing.
///
/// The add page is the main screen; settings open over it from a gear. The shell
/// shows a banner only while something needs the user's attention: a lost
/// connection or a warning pushed by the core. Events arrive on a background
/// thread and are marshalled to the UI thread before any collection is touched.
///
/// After an application update the core keeps a restart marker until the window
/// confirms that cookies, settings and downloads are back from the database.
/// The overlay covers the window during that load, so the user never sees a
/// half-restored page.
/// </summary>
public sealed partial class MainWindowViewModel : ObservableObject, IDisposable
{
    private readonly CoreHostService _host;
    private readonly ThemeService _theme = new();
    private CancellationTokenSource? _lifetime;
    private string _bannerCode = string.Empty;
    private string _bannerDetail = string.Empty;
    private bool _loaded;
    private bool _initializing;
    private bool _reloading;

    [ObservableProperty]
    private bool _isSettingsOpen;

    [ObservableProperty]
    private string _banner = string.Empty;

    [ObservableProperty]
    private bool _hasBanner;

    [ObservableProperty]
    private bool _isUpdatingApplication;

    [ObservableProperty]
    private bool _isUpdateProgressIndeterminate;

    [ObservableProperty]
    private double _updateProgress;

    public MainWindowViewModel(CoreHostService host)
    {
        _host = host;
        Add = new AddViewModel(host);
        Settings = new SettingsViewModel(host, _theme);
    }

    public AddViewModel Add { get; }

    public SettingsViewModel Settings { get; }

    /// <summary>Raised when an installer replaces the application files.</summary>
    public event Action? ShutdownRequested;

    public async Task InitializeAsync()
    {
        _lifetime = new CancellationTokenSource();
        _host.EventReceived += OnEvent;
        _host.ConnectionChanged += OnConnectionChanged;
        _host.SnapshotReceived += OnSnapshot;
        _host.ShutdownRequested += OnShutdownRequested;
        Localizer.Instance.PropertyChanged += OnLocalizerChanged;

        _initializing = true;
        try
        {
            await _host.ConnectAsync(_lifetime.Token);
            // Show the update overlay before pages load, so a restart after an
            // installer never exposes a half-restored window.
            await RefreshUpdateStatusAsync(_lifetime.Token);
            await LoadAsync(_lifetime.Token);
            _loaded = true;
            await CompleteUpdateAsync(_lifetime.Token);
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() =>
            {
                // A failed restore must never leave the window covered: the
                // user gets the reason and the page becomes usable.
                IsUpdatingApplication = false;
                UpdateProgress = 0;
                IsUpdateProgressIndeterminate = false;
            });
            await SetBannerAsync("error.request.failed", ErrorMessage.Describe(error));
        }
        finally
        {
            _initializing = false;
        }
    }

    /// <summary>
    /// Loads every piece of state the window renders.
    ///
    /// The order matters: settings and the options catalog are applied before
    /// the update overlay is removed, because the parameters card reads the
    /// stored defaults and its lists are built from the catalog.
    /// </summary>
    private async Task LoadAsync(CancellationToken cancellationToken)
    {
        var snapshot = await _host.RefreshSnapshotAsync(cancellationToken);
        await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => ApplySnapshot(snapshot));
        await Settings.LoadCookiesAsync();
        await Settings.LoadSystemInfoAsync();
        await Add.LoadAsync(cancellationToken);
    }

    /// <summary>
    /// Confirms that the new build loaded its data.
    ///
    /// The core removes the restart marker only after this request, so a
    /// failure to load reports the reason and releases the overlay instead of
    /// covering the window forever.
    /// </summary>
    private async Task CompleteUpdateAsync(CancellationToken cancellationToken)
    {
        var status = await _host.ReadyAsync(cancellationToken);
        if (status is not null)
        {
            ApplyUpdate(status);
        }
    }

    /// <summary>
    /// Loads the update status once the connection is ready.
    ///
    /// A maintenance pass can start before the window exists, so the overlay
    /// must be reconstructed from the stored status instead of waiting for the
    /// next change event.
    /// </summary>
    private async Task RefreshUpdateStatusAsync(CancellationToken cancellationToken)
    {
        var response = await _host.CallAsync(Requests.UpdateStatus(), cancellationToken);
        if (response.KindCase == Response.KindOneofCase.UpdateStatus)
        {
            ApplyUpdate(response.UpdateStatus);
        }
    }

    private void OnConnectionChanged(bool connected)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            if (connected)
            {
                ClearBanner();
                if (_initializing)
                {
                    // The first initialization loads the state itself. A
                    // reconnect after its failure goes through the path below.
                    return;
                }
                // The snapshot is refreshed before this event, but cookies and
                // the update block are separate requests. Reloading them here
                // makes a reconnect show the current state instead of the one
                // from before the connection was lost.
                _ = ReloadAfterReconnectAsync();
                return;
            }
            SetBanner("core.disconnected", Localizer.Instance["status.reconnecting"]);
        });
    }

    private async Task ReloadAfterReconnectAsync()
    {
        if (_reloading)
        {
            return;
        }
        _reloading = true;
        try
        {
            var token = _lifetime?.Token ?? CancellationToken.None;
            if (!_loaded)
            {
                // The first connection failed before the page was filled. A
                // successful reconnect must complete the same initialization,
                // otherwise the window stays on an empty shell.
                await RefreshUpdateStatusAsync(token);
                await LoadAsync(token);
                _loaded = true;
                await CompleteUpdateAsync(token);
            }
            else
            {
                await Settings.LoadCookiesAsync();
                await Settings.LoadSystemInfoAsync();
                await RefreshUpdateStatusAsync(token);
                await Add.LoadAsync(token);
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception error)
        {
            // The connection can drop again while these requests run. The next
            // reconnect repeats the reload.
            await SetBannerAsync("error.request.failed", ErrorMessage.Describe(error));
        }
        finally
        {
            _reloading = false;
        }
    }

    private void OnSnapshot(SnapshotDto snapshot)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() => ApplySnapshot(snapshot));
    }

    /// <summary>Applies one stored snapshot to the pages.</summary>
    private void ApplySnapshot(SnapshotDto snapshot)
    {
        var settings = snapshot.Settings ?? new SettingsDto();
        Settings.Apply(settings);
        Add.Parameters.Apply(settings);
        Add.Parameters.ApplyOptionsCatalog(snapshot.OptionsCatalog);
        Add.Parameters.ApplyOutputRoot(snapshot.OutputRoot);
        Add.Downloads.ApplySnapshot(snapshot.Jobs, snapshot.Tasks);
        _theme.Apply(settings.Theme);
        HasBanner = false;
        _bannerCode = string.Empty;
    }

    private void OnEvent(Event value)
    {
        // A probe is a headless detail: the add page sends one quick download
        // request and the core resolves the source itself, so probe events never
        // reach the window.
        if (value.KindCase == Event.KindOneofCase.Probe)
        {
            return;
        }
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Add.Downloads.HandleEvent(value);
            if (value.KindCase == Event.KindOneofCase.SettingsChanged)
            {
                var settings = value.SettingsChanged.Settings;
                if (settings is not null)
                {
                    Settings.Apply(settings);
                    Add.Parameters.Apply(settings);
                    _theme.Apply(settings.Theme);
                    // The stored cookie selection may have been replaced by the
                    // core, so the jar list follows the same snapshot instead of
                    // a local guess. The output folder lives in the parameters
                    // card, so it follows the change too.
                    _ = ReloadSettingsSideEffectsAsync();
                }
            }
            if (value.KindCase == Event.KindOneofCase.UpdateChanged)
            {
                var status = value.UpdateChanged.Status;
                if (status is not null)
                {
                    ApplyUpdate(status);
                }
            }
            if (value.KindCase == Event.KindOneofCase.ToolchainInstallProgress)
            {
                Settings.ApplyToolchainProgress(value.ToolchainInstallProgress);
            }
            if (value.KindCase == Event.KindOneofCase.Warning)
            {
                SetBanner(
                    value.Warning.Code,
                    ErrorMessage.ForCode(value.Warning.Code, value.Warning.Message));
            }
        });
    }

    /// <summary>
    /// Reloads the state that a settings event does not carry directly.
    ///
    /// Cookies and the active output folder are separate core reads, so they
    /// follow a settings change asynchronously. The helper contains any failure
    /// so a transient connection loss cannot become an unobserved task error.
    /// </summary>
    private async Task ReloadSettingsSideEffectsAsync()
    {
        try
        {
            await Settings.LoadCookiesAsync();
            await Add.Parameters.LoadAsync(CancellationToken.None);
        }
        catch (Exception)
        {
            // The next settings event or reconnect reloads both blocks again.
        }
    }

    /// <summary>
    /// Routes one status to the settings block and the overlay.
    /// </summary>
    private void ApplyUpdate(UpdateStatusDto status)
    {
        Settings.ApplyUpdate(status);
        ApplyUpdateOverlay(status);
    }

    /// <summary>
    /// Drives the full-window update overlay.
    ///
    /// Only an application update shows it: a toolchain install keeps working
    /// in the background and must not cover the page. A restart pending state
    /// covers the window until the new build confirms that its data is loaded,
    /// which is the last step of a seamless update.
    /// </summary>
    private void ApplyUpdateOverlay(UpdateStatusDto status)
    {
        var installing = status.State is "downloading_application" or "restarting";
        var application = status.Application;
        IsUpdatingApplication = status.RestartPending
            || (installing && application is { UpdateAvailable: true });
        if (!IsUpdatingApplication)
        {
            UpdateProgress = 0;
            IsUpdateProgressIndeterminate = false;
            if (!string.IsNullOrEmpty(status.RestartError))
            {
                SetBanner(status.RestartError, ErrorMessage.ForCode(status.RestartError));
            }
            return;
        }
        var total = application?.TotalBytes ?? 0;
        var downloaded = application?.DownloadedBytes ?? 0;
        IsUpdateProgressIndeterminate = status.RestartPending || total == 0;
        UpdateProgress = status.RestartPending || total == 0
            ? 0
            : Math.Clamp(downloaded * 100.0 / total, 0, 100);
    }

    /// <summary>
    /// Raises the shutdown request on the UI thread.
    ///
    /// The installer event arrives on the pipe reader, but closing the window
    /// and the application lifetime is UI work.
    /// </summary>
    private void OnShutdownRequested()
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() => ShutdownRequested?.Invoke());
    }

    private void OnLocalizerChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Add.RefreshLocalization();
            Settings.RefreshLocalization();
            if (_bannerCode.Length == 0)
            {
                return;
            }
            Banner = _bannerCode == "core.disconnected"
                ? Localizer.Instance["status.reconnecting"]
                : ErrorMessage.ForCode(_bannerCode, _bannerDetail);
        });
    }

    private async Task SetBannerAsync(string code, string text)
    {
        await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() =>
        {
            SetBanner(code, text);
        });
    }

    private void SetBanner(string code, string text, string detail = "")
    {
        _bannerCode = code;
        _bannerDetail = detail;
        Banner = text;
        HasBanner = true;
    }

    private void ClearBanner()
    {
        _bannerCode = string.Empty;
        _bannerDetail = string.Empty;
        Banner = string.Empty;
        HasBanner = false;
    }

    /// <summary>Opens the settings page over the add page.</summary>
    [RelayCommand]
    private void OpenSettings()
    {
        IsSettingsOpen = true;
        // The jar list and the output folder can change while the page is
        // closed, so the page refreshes both when it becomes visible.
        _ = Settings.LoadCookiesAsync();
        _ = Add.Parameters.LoadAsync(CancellationToken.None);
    }

    /// <summary>Returns to the add page when settings are open.</summary>
    public void CloseSettings()
    {
        if (!IsSettingsOpen)
        {
            return;
        }
        IsSettingsOpen = false;
    }

    [RelayCommand]
    private void DismissBanner()
    {
        ClearBanner();
    }

    /// <summary>
    /// Stops the core before the application exits.
    ///
    /// The lifetime is cancelled first so the reconnect loop cannot start a new
    /// core while the old one is closing. The core pauses active jobs before it
    /// exits, so a quit never loses a partial download.
    /// </summary>
    public async Task ShutdownCoreAsync()
    {
        _lifetime?.Cancel();
        await _host.ShutdownAsync();
    }

    public void Dispose()
    {
        _lifetime?.Cancel();
        Add.Dispose();
        Settings.Dispose();
        _host.EventReceived -= OnEvent;
        _host.ConnectionChanged -= OnConnectionChanged;
        _host.SnapshotReceived -= OnSnapshot;
        _host.ShutdownRequested -= OnShutdownRequested;
        Localizer.Instance.PropertyChanged -= OnLocalizerChanged;
        _ = DisposeHostAsync();
        _lifetime?.Dispose();
    }

    private async Task DisposeHostAsync()
    {
        await _host.DisposeAsync();
    }
}
