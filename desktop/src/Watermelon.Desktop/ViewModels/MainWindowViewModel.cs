using System.Collections.ObjectModel;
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
        Queue = new QueueViewModel(host);
        Settings = new SettingsViewModel(host, _theme);
        Diagnostics = new DiagnosticsViewModel(host);
        CurrentPage = Add;
    }

    public AddViewModel Add { get; }

    public QueueViewModel Queue { get; }

    public SettingsViewModel Settings { get; }

    public DiagnosticsViewModel Diagnostics { get; }

    public ObservableCollection<NavigationItem> Navigation { get; } = new()
    {
        new NavigationItem("add", "nav.add"),
        new NavigationItem("queue", "nav.queue"),
        new NavigationItem("settings", "nav.settings"),
        new NavigationItem("diagnostics", "nav.diagnostics"),
    };

    public async Task InitializeAsync()
    {
        _lifetime = new CancellationTokenSource();
        _host.EventReceived += OnEvent;
        _host.ConnectionChanged += OnConnectionChanged;
        _host.SnapshotReceived += OnSnapshot;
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
        await Queue.LoadAsync(cancellationToken);
        await Settings.LoadRootsAsync();
        await Settings.LoadCookiesAsync();
        await Diagnostics.LoadAsync(cancellationToken);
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
            _theme.Apply(snapshot.Settings?.Theme ?? "system");
            _ = Settings.LoadCookiesAsync();
            HasBanner = false;
        });
    }

    private void OnEvent(Event value)
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(() =>
        {
            Queue.HandleEvent(value);
            Add.HandleEvent(value);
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
            "queue" => Queue,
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

    public void Dispose()
    {
        _lifetime?.Cancel();
        Settings.Dispose();
        _host.EventReceived -= OnEvent;
        _host.ConnectionChanged -= OnConnectionChanged;
        _host.SnapshotReceived -= OnSnapshot;
        Localizer.Instance.PropertyChanged -= OnLocalizerChanged;
        _ = DisposeHostAsync();
        _lifetime?.Dispose();
    }

    private async Task DisposeHostAsync()
    {
        await _host.DisposeAsync();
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
