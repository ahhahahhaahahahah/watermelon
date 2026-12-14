using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Markup.Xaml;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Desktop.ViewModels;
using Watermelon.Desktop.Views;
using Watermelon.Desktop.Windows;

namespace Watermelon.Desktop;

/// <summary>
/// Application lifetime, tray ownership and single-instance activation.
///
/// Closing the window hides it and the same instance is shown again from the
/// tray or from a later launch; minimizing keeps the window on the taskbar.
/// Only an explicit quit or an installer restart ends the process.
/// </summary>
public partial class App : Application, IDisposable
{
    private MainWindowViewModel? _main;
    private TrayIcon? _tray;
    private MainWindow? _window;
    private SingleInstance? _instance;
    private bool _quitting;

    public override void Initialize()
    {
        AvaloniaXamlLoader.Load(this);
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            // The activation event is how a later launch reaches this window,
            // so the subscription lives for the whole application lifetime.
            _instance = SingleInstance.Current;
            if (_instance is not null)
            {
                _instance.ActivationRequested += OnActivationRequested;
            }
            var host = new CoreHostService();
            _main = new MainWindowViewModel(host);
            var window = new MainWindow { DataContext = _main };
            _window = window;
            desktop.MainWindow = window;
            desktop.ShutdownMode = ShutdownMode.OnExplicitShutdown;
            window.Closing += OnWindowClosing;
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

        _tray = new TrayIcon
        {
            Icon = BrandMark.Icon,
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

    /// <summary>
    /// Brings the existing window to the front.
    ///
    /// The activation event arrives on the listener thread of the instance
    /// guard, so the window is touched only after the dispatcher takes over.
    /// </summary>
    private void OnActivationRequested()
    {
        Avalonia.Threading.Dispatcher.UIThread.Post(ShowWindow);
    }

    private void OnTrayOpen(object? sender, EventArgs e)
    {
        ShowWindow();
    }

    private void ShowWindow()
    {
        if (_window is null)
        {
            return;
        }
        _window.Show();
        _window.WindowState = WindowState.Normal;
        _window.Activate();
    }

    private async void OnTrayQuit(object? sender, EventArgs e)
    {
        await QuitAsync(stopCore: true);
    }

    private void OnShutdownRequested()
    {
        _ = QuitAsync(stopCore: false);
    }

    /// <summary>
    /// Ends the application.
    ///
    /// Quitting stops the core as well: the core is a separate process, so
    /// leaving it behind would keep the database and the pipe busy with no
    /// window to serve. An update restart is the exception, because the core is
    /// already closing for the installer and only the client has to leave.
    /// </summary>
    private async Task QuitAsync(bool stopCore)
    {
        if (_quitting)
        {
            return;
        }
        _quitting = true;
        try
        {
            if (stopCore && _main is not null)
            {
                await _main.ShutdownCoreAsync();
            }
        }
        catch (Exception)
        {
            // A core that cannot be reached must not keep the window alive: the
            // idle watchdog stops it once the client is gone.
        }
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            desktop.Shutdown();
        }
    }

    public void Dispose()
    {
        if (_instance is not null)
        {
            _instance.ActivationRequested -= OnActivationRequested;
            _instance = null;
        }
        if (_main is not null)
        {
            _main.ShutdownRequested -= OnShutdownRequested;
        }
        if (_window is not null)
        {
            _window.Closing -= OnWindowClosing;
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
