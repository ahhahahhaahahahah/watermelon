using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Shell view model: navigation, connection banner and event routing.
///
/// Events arrive on a background thread and are marshalled to the UI thread
/// before any collection is touched. The shell shows a banner only while the
/// connection to the core is being restored; a connected core is the normal
/// state and needs no permanent indicator.
/// </summary>
public sealed partial class MainWindowViewModel : ObservableObject, IDisposable
{
    private readonly CoreHostService _host;
    private readonly ThemeService _theme = new();
    private CancellationTokenSource? _lifetime;
    private bool _reconnecting;

    [ObservableProperty]
    private ViewModelBase? _currentPage;

    [ObservableProperty]
    private string _currentKey = "add";

    [ObservableProperty]
    private string _banner = string.Empty;

    [ObservableProperty]
    private bool _hasBanner;

    public MainWindowViewModel(CoreHostService host)
    {
        _host = host;
        Add = new AddViewModel(host);
        Settings = new SettingsViewModel(host, _theme);
        CurrentPage = Add;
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

        try
        {
            await _host.ConnectAsync(_lifetime.Token);
            await RefreshAllAsync(_lifetime.Token);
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
                    Settings.ApplyUpdate(status);
                }
            }
            if (value.KindCase == Event.KindOneofCase.Warning)
            {
                Banner = $"{value.Warning.Code}: {value.Warning.Message}";
                HasBanner = true;
            }
        });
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
            if (_reconnecting)
            {
                Banner = Localizer.Instance["status.reconnecting"];
            }
        });
    }

    [RelayCommand]
    private void Navigate(string key)
    {
        CurrentKey = key;
        CurrentPage = key switch
        {
            "settings" => Settings,
            _ => Add,
        };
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
