using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Input.Platform;
using Avalonia.Interactivity;
using Watermelon.Desktop.ViewModels;

namespace Watermelon.Desktop.Views;

public partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();
        Icon = BrandMark.Icon;
        Opened += (_, _) => ApplyBackdrop();
        ActualThemeVariantChanged += (_, _) => ApplyBackdrop();
    }

    /// <summary>
    /// Applies the Mica backdrop and the themed title bar for the active
    /// variant. Called on open and again when the user switches the theme.
    /// </summary>
    private void ApplyBackdrop()
    {
        if (!Windows.WindowsIntegration.IsSupported)
        {
            return;
        }
        var handle = TryGetPlatformHandle();
        if (handle is null)
        {
            return;
        }
        var dark = ActualThemeVariant == Avalonia.Styling.ThemeVariant.Dark;
        Windows.WindowsIntegration.EnableMica(handle.Handle, dark);
    }

    /// <summary>
    /// Handles the back mouse button.
    ///
    /// The only navigation the shell has is the settings page over the add
    /// page, so the back button closes settings and does nothing anywhere else.
    /// </summary>
    protected override void OnPointerPressed(PointerPressedEventArgs e)
    {
        base.OnPointerPressed(e);
        var properties = e.GetCurrentPoint(this).Properties;
        if (!properties.IsXButton1Pressed || DataContext is not MainWindowViewModel viewModel)
        {
            return;
        }
        viewModel.CloseSettings();
        e.Handled = true;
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
