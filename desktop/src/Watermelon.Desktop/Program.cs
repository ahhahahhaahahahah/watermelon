using Avalonia;
using Watermelon.Desktop.Windows;

namespace Watermelon.Desktop;

internal static class Program
{
    [STAThread]
    public static void Main(string[] args)
    {
        WindowsIntegration.Initialize();
        // A later launch only asks the running instance to show its window; it
        // never creates a second window or a second tray icon.
        if (SingleInstance.Acquire() is null)
        {
            return;
        }
        try
        {
            BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);
        }
        finally
        {
            SingleInstance.Current?.Dispose();
        }
    }

    public static AppBuilder BuildAvaloniaApp()
    {
        return AppBuilder.Configure<App>()
            .UsePlatformDetect()
            .WithInterFont()
            .LogToTrace();
    }
}
