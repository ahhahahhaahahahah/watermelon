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
/// The add page is the main screen; settings open over it from the header. The
/// shell shows a banner only while something needs the user's attention: a lost
/// connection or a warning pushed by the core. Events arrive on a background
/// thread and are marshalled to the UI thread before any collection is touched.
/// </summary>
public sealed partial class MainWindowViewModel : ObservableObject, IDisposable
{
    private readonly CoreHostService _host;
    private readonly ThemeService _theme = new();
    private CancellationTokenSource? _lifetime;
    private bool _reconnecting;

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

    /// <summary>Tooltip of the header button: settings, or back to the add page.</summary>
    public string SettingsToggleTip => IsSettingsOpen
        ? Localizer.Instance["common.back"]
        : Localizer.Instance["settings.title"];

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

        try
        {
            await _host.ConnectAsync(_lifetime.Token);
            await RefreshAllAsync(_lifetime.Token);
            await RefreshUpdateStatusAsync(_lifetime.Token);
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() =>
            {
                Banner = error.Message;
                HasBanner = true;
            });
        }
    }

    private async Task RefreshAllAsync(CancellationToken cancellationToken)
    {
        await Add.LoadAsync(cancellationToken);
        await Settings.LoadOutputRootAsync();
        await Settings.LoadCookiesAsync();
        await Settings.LoadSystemInfoAsync();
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
            _reconnecting = !connected;
            if (connected)
            {
                HasBanner = false;
                Banner = string.Empty;
                return;
            }
            Banner = Localizer.Instance["status.reconnecting"];
            HasBanner = true;
        });
    }

    private void OnSnapshot(SnapshotDto snapshot)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Settings.Apply(snapshot.Settings ?? new SettingsDto());
            Settings.ApplyOutputRoot(snapshot.OutputRoot);
            Settings.ApplyOptionsCatalog(snapshot.OptionsCatalog);
            Add.ApplyOptionsCatalog(snapshot.OptionsCatalog);
            _theme.Apply(snapshot.Settings?.Theme ?? "system");
            _ = Add.Downloads.LoadAsync(CancellationToken.None);
            _ = Settings.LoadCookiesAsync();
            HasBanner = false;
        });
    }

    private void OnEvent(Event value)
    {
        // The downloads section renders job aggregates only. Task-level events
        // are a headless detail and must not reach the desktop thread.
        if (value.KindCase is Event.KindOneofCase.TaskChanged or Event.KindOneofCase.TaskProgress)
        {
            return;
        }
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            if (value.KindCase == Event.KindOneofCase.Probe)
            {
                Add.HandleEvent(value);
                return;
            }
            Add.Downloads.HandleEvent(value);
            if (value.KindCase == Event.KindOneofCase.SettingsChanged)
            {
                var settings = value.SettingsChanged.Settings;
                if (settings is not null)
                {
                    Settings.Apply(settings);
                    _theme.Apply(settings.Theme);
                    _ = Settings.LoadOutputRootAsync();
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
            if (value.KindCase == Event.KindOneofCase.Warning)
            {
                Banner = $"{value.Warning.Code}: {value.Warning.Message}";
                HasBanner = true;
            }
        });
    }

    /// <summary>Routes one status to the settings block and the overlay.</summary>
    private void ApplyUpdate(UpdateStatusDto status)
    {
        Settings.ApplyUpdate(status);
        ApplyUpdateOverlay(status);
    }

    /// <summary>
    /// Drives the full-window update overlay.
    ///
    /// Only an application update shows it: a toolchain install keeps working
    /// in the background and must not cover the page. The overlay disappears on
    /// every other state, including a failure.
    /// </summary>
    private void ApplyUpdateOverlay(UpdateStatusDto status)
    {
        var installing = status.State is "downloading_application" or "restarting";
        var application = status.Application;
        IsUpdatingApplication = installing && application is { UpdateAvailable: true };
        if (!IsUpdatingApplication)
        {
            UpdateProgress = 0;
            IsUpdateProgressIndeterminate = false;
            return;
        }
        var total = application?.TotalBytes ?? 0;
        var downloaded = application?.DownloadedBytes ?? 0;
        IsUpdateProgressIndeterminate = total == 0;
        UpdateProgress = total == 0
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
            OnPropertyChanged(nameof(SettingsToggleTip));
            if (_reconnecting)
            {
                Banner = Localizer.Instance["status.reconnecting"];
            }
        });
    }

    /// <summary>Opens the settings page over the add page, or returns to it.</summary>
    [RelayCommand]
    private void ToggleSettings()
    {
        IsSettingsOpen = !IsSettingsOpen;
        OnPropertyChanged(nameof(SettingsToggleTip));
    }

    [RelayCommand]
    private void DismissBanner()
    {
        HasBanner = false;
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
