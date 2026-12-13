using Avalonia.Controls;
using Avalonia.Input.Platform;
using Avalonia.Interactivity;
using Watermelon.Desktop.ViewModels;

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

    /// <summary>
    /// Copies the banner text to the clipboard.
    ///
    /// The clipboard belongs to the operating system and can be locked by
    /// another process for a moment. A failed copy leaves the banner in place,
    /// so the user can select the text instead of losing it.
    /// </summary>
    private async void OnCopyBanner(object? sender, RoutedEventArgs e)
    {
        if (DataContext is not MainWindowViewModel viewModel || string.IsNullOrEmpty(viewModel.Banner))
        {
            return;
        }
        var clipboard = TopLevel.GetTopLevel(this)?.Clipboard;
        if (clipboard is null)
        {
            return;
        }
        try
        {
            await clipboard.SetTextAsync(viewModel.Banner);
        }
        catch (Exception)
        {
            // The clipboard is a shared OS service; a busy owner is not an
            // application error and the banner stays readable.
        }
    }
}
