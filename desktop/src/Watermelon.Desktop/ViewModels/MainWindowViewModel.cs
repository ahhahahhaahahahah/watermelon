using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Shell view model: navigation, connection status and event routing.
///
/// Events arrive on a background thread and are marshalled to the UI thread
/// before any collection is touched.
/// </summary>
public sealed partial class MainWindowViewModel : ObservableObject, IDisposable
{
    private readonly CoreHostService _host;
    private readonly ThemeService _theme = new();
    private CancellationTokenSource? _lifetime;

    [ObservableProperty]
    private ViewModelBase? _currentPage;

    [ObservableProperty]
    private string _currentKey = "add";

    [ObservableProperty]
    private string _status = "connecting";

    [ObservableProperty]
    private string _banner = string.Empty;

    [ObservableProperty]
    private bool _hasBanner;

    [ObservableProperty]
    private string _title = "Watermelon";

    public MainWindowViewModel(CoreHostService host)
    {
        _host = host;
        Add = new AddViewModel(host);
        Queue = new QueueViewModel(host);
        Library = new LibraryViewModel(host);
        Tools = new ToolsViewModel(host);
        Settings = new SettingsViewModel(host, _theme);
        Diagnostics = new DiagnosticsViewModel(host);
        CurrentPage = Add;
    }

    public AddViewModel Add { get; }

    public QueueViewModel Queue { get; }

    public LibraryViewModel Library { get; }

    public ToolsViewModel Tools { get; }

    public SettingsViewModel Settings { get; }

    public DiagnosticsViewModel Diagnostics { get; }

    public ObservableCollection<NavigationItem> Navigation { get; } = new()
    {
        new NavigationItem("add", "nav.add"),
        new NavigationItem("queue", "nav.queue"),
        new NavigationItem("library", "nav.library"),
        new NavigationItem("tools", "nav.tools"),
        new NavigationItem("settings", "nav.settings"),
        new NavigationItem("diagnostics", "nav.diagnostics"),
    };

    public string StatusLabel => Status switch
    {
        "connected" => Localizer.Instance["status.connected"],
        "disconnected" => Localizer.Instance["status.disconnected"],
        _ => Localizer.Instance["status.connecting"],
    };

    public bool IsConnected => Status == "connected";

    public async Task InitializeAsync()
    {
        _lifetime = new CancellationTokenSource();
        _host.EventReceived += OnEvent;
        _host.StatusChanged += HandleStatusChanged;
        _host.SnapshotReceived += OnSnapshot;
        Localizer.Instance.PropertyChanged += OnLocalizerChanged;

        try
        {
            await _host.ConnectAsync(_lifetime.Token).ConfigureAwait(false);
            await RefreshAllAsync(_lifetime.Token).ConfigureAwait(false);
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() =>
            {
                Banner = error.Message;
                HasBanner = true;
                Status = "disconnected";
            });
        }
    }

    private async Task RefreshAllAsync(CancellationToken cancellationToken)
    {
        await Queue.LoadAsync(cancellationToken).ConfigureAwait(false);
        await Library.LoadAsync(cancellationToken).ConfigureAwait(false);
        await Tools.LoadAsync(cancellationToken).ConfigureAwait(false);
        await Settings.LoadRootsAsync().ConfigureAwait(false);
        await Settings.LoadCookiesAsync().ConfigureAwait(false);
        await Diagnostics.LoadAsync(cancellationToken).ConfigureAwait(false);
    }

    private void HandleStatusChanged(string status)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Status = status;
            OnPropertyChanged(nameof(StatusLabel));
            OnPropertyChanged(nameof(IsConnected));
        });
    }

    private void OnSnapshot(SnapshotDto snapshot)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Settings.Apply(snapshot.Settings ?? new SettingsDto());
            _theme.Apply(snapshot.Settings?.Theme ?? "system");
            _ = Settings.LoadCookiesAsync();
            if (snapshot.Toolchain is null)
            {
                Banner = Localizer.Instance["status.toolchain_missing"];
                HasBanner = true;
            }
            else
            {
                HasBanner = false;
            }
        });
    }

    private void OnEvent(Event value)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Queue.HandleEvent(value);
            Add.HandleEvent(value);
            Library.HandleEvent(value);
            Tools.HandleEvent(value);
            if (value.KindCase == Event.KindOneofCase.SettingsChanged)
            {
                var settings = value.SettingsChanged.Settings;
                if (settings is not null)
                {
                    Settings.Apply(settings);
                    _theme.Apply(settings.Theme);
                }
            }
            if (value.KindCase == Event.KindOneofCase.Warning)
            {
                Banner = $"{value.Warning.Code}: {value.Warning.Message}";
                HasBanner = true;
            }
        });
    }

    private void OnLocalizerChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Add.RefreshLocalization();
            Queue.RefreshLocalization();
            Library.RefreshLocalization();
            Tools.RefreshLocalization();
            Settings.RefreshLocalization();
            Diagnostics.RefreshLocalization();
            foreach (var job in Queue.Jobs)
            {
                job.RefreshLocalization();
            }
            foreach (var task in Queue.Tasks)
            {
                task.RefreshLocalization();
            }
            foreach (var item in Add.Items)
            {
                item.RefreshLocalization();
            }
            OnPropertyChanged(nameof(StatusLabel));
        });
    }

    [RelayCommand]
    private void Navigate(string key)
    {
        CurrentKey = key;
        CurrentPage = key switch
        {
            "queue" => Queue,
            "library" => Library,
            "tools" => Tools,
            "settings" => Settings,
            "diagnostics" => Diagnostics,
            _ => Add,
        };
    }

    [RelayCommand]
    private void DismissBanner()
    {
        HasBanner = false;
    }

    [RelayCommand]
    private async Task ShutdownAsync()
    {
        try
        {
            await _host.CallAsync(Requests.Shutdown(pauseActive: true), CancellationToken.None)
                .ConfigureAwait(false);
        }
        catch (Exception)
        {
        }
    }

    public void Dispose()
    {
        _lifetime?.Cancel();
        _host.EventReceived -= OnEvent;
        _host.StatusChanged -= HandleStatusChanged;
        _host.SnapshotReceived -= OnSnapshot;
        Localizer.Instance.PropertyChanged -= OnLocalizerChanged;
        _ = DisposeHostAsync();
        _lifetime?.Dispose();
    }

    private async Task DisposeHostAsync()
    {
        await _host.DisposeAsync().ConfigureAwait(false);
    }
}

/// <summary>Navigation entry shown in the sidebar.</summary>
public sealed class NavigationItem
{
    public NavigationItem(string key, string labelKey)
    {
        Key = key;
        LabelKey = labelKey;
    }

    public string Key { get; }

    public string LabelKey { get; }
}
