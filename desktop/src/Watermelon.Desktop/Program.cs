using Avalonia;
using Watermelon.Desktop.Windows;

namespace Watermelon.Desktop;

internal static class Program
{
    [STAThread]
    public static void Main(string[] args)
    {
        WindowsIntegration.Initialize();
        BuildAvaloniaApp().StartWithClassicDesktopLifetime(args);
    }

    public static AppBuilder BuildAvaloniaApp()
    {
        return AppBuilder.Configure<App>()
            .UsePlatformDetect()
            .WithInterFont()
            .LogToTrace();
    }
}
