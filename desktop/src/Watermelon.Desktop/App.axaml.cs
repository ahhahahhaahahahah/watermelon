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

/// <summary>
/// Application lifetime and tray ownership.
///
/// The window is never destroyed by a close or a minimize: it is hidden and the
/// same instance is shown again from the tray. Only an explicit quit or an
/// installer restart ends the process.
/// </summary>
public partial class App : Application, IDisposable
{
    private MainWindowViewModel? _main;
    private TrayIcon? _tray;
    private MainWindow? _window;
    private bool _quitting;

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
            _window = window;
            desktop.MainWindow = window;
            desktop.ShutdownMode = ShutdownMode.OnExplicitShutdown;
            window.Closing += OnWindowClosing;
            window.PropertyChanged += OnWindowPropertyChanged;
            _main.ShutdownRequested += OnShutdownRequested;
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

    private void OnWindowClosing(object? sender, WindowClosingEventArgs e)
    {
        if (_quitting)
        {
            return;
        }
        e.Cancel = true;
        _window?.Hide();
    }

    private void OnWindowPropertyChanged(object? sender, AvaloniaPropertyChangedEventArgs e)
    {
        if (e.Property == Window.WindowStateProperty && _window?.WindowState == WindowState.Minimized)
        {
            _window.Hide();
        }
    }

    private void OnTrayOpen(object? sender, EventArgs e)
    {
        if (_window is null)
        {
            return;
        }
        _window.Show();
        _window.WindowState = WindowState.Normal;
        _window.Activate();
    }

    private void OnTrayQuit(object? sender, EventArgs e)
    {
        Quit();
    }

    private void OnShutdownRequested()
    {
        Quit();
    }

    private void Quit()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            _quitting = true;
            desktop.Shutdown();
        }
    }

    public void Dispose()
    {
        if (_main is not null)
        {
            _main.ShutdownRequested -= OnShutdownRequested;
        }
        if (_window is not null)
        {
            _window.Closing -= OnWindowClosing;
            _window.PropertyChanged -= OnWindowPropertyChanged;
            _window = null;
        }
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
