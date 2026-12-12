using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Markup.Xaml;
using Avalonia.Platform;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Desktop.ViewModels;
using Watermelon.Desktop.Views;

namespace Watermelon.Desktop;

public partial class App : Application, IDisposable
{
    private MainWindowViewModel? _main;
    private TrayIcon? _tray;

    public override void Initialize()
    {
        AvaloniaXamlLoader.Load(this);
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            var host = new CoreHostService();
            _main = new MainWindowViewModel(host);
            var window = new MainWindow { DataContext = _main };
            desktop.MainWindow = window;
            desktop.ShutdownMode = ShutdownMode.OnExplicitShutdown;
            desktop.Exit += (_, _) => Dispose();
            CreateTray();
            _ = _main.InitializeAsync();
        }

        base.OnFrameworkInitializationCompleted();
    }

    private void CreateTray()
    {
        var open = new NativeMenuItem(Localizer.Instance["tray.open"]);
        open.Click += OnTrayOpen;
        var quit = new NativeMenuItem(Localizer.Instance["tray.quit"]);
        quit.Click += OnTrayQuit;
        var menu = new NativeMenu();
        menu.Items.Add(open);
        menu.Items.Add(new NativeMenuItemSeparator());
        menu.Items.Add(quit);

        Localizer.Instance.PropertyChanged += (_, _) =>
        {
            open.Header = Localizer.Instance["tray.open"];
            quit.Header = Localizer.Instance["tray.quit"];
        };

        var icon = new WindowIcon(AssetLoader.Open(new Uri("avares://Watermelon/Assets/watermelon.ico")));
        _tray = new TrayIcon
        {
            Icon = icon,
            ToolTipText = "Watermelon",
            Menu = menu,
            IsVisible = true,
        };
        _tray.Clicked += OnTrayOpen;
        TrayIcon.SetIcons(this, new TrayIcons { _tray });
    }

    private void OnTrayOpen(object? sender, EventArgs e)
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop &&
            desktop.MainWindow is { } window)
        {
            window.Show();
            window.WindowState = WindowState.Normal;
            window.Activate();
        }
    }

    private void OnTrayQuit(object? sender, EventArgs e)
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            desktop.Shutdown();
        }
    }

    public void Dispose()
    {
        if (_tray is not null)
        {
            _tray.IsVisible = false;
            _tray.Dispose();
            _tray = null;
        }
        _main?.Dispose();
        _main = null;
        GC.SuppressFinalize(this);
    }
}
