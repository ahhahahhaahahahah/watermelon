using Avalonia.Controls;

namespace Watermelon.Desktop.Views;

public partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();
        Opened += (_, _) =>
        {
            if (Windows.WindowsIntegration.IsSupported)
            {
                var handle = TryGetPlatformHandle();
                if (handle is not null)
                {
                    var dark = ActualThemeVariant == Avalonia.Styling.ThemeVariant.Dark;
                    Windows.WindowsIntegration.EnableMica(handle.Handle, dark);
                }
            }
        };
    }
}
