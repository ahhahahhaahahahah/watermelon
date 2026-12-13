using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.Platform.Storage;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.ViewModels;

namespace Watermelon.Desktop.Views;

public partial class SettingsView : UserControl
{
    private static readonly string[] CookieFilePatterns = { "*.txt" };

    private static readonly FilePickerFileType[] CookieFileTypes =
    {
        new FilePickerFileType("Netscape cookie file")
        {
            Patterns = CookieFilePatterns,
        },
    };

    public SettingsView()
    {
        InitializeComponent();
    }

    /// <summary>Returns to the add page from the settings header.</summary>
    private void OnBack(object? sender, RoutedEventArgs e)
    {
        if (TopLevel.GetTopLevel(this)?.DataContext is MainWindowViewModel viewModel)
        {
            viewModel.CloseSettings();
        }
    }

    /// <summary>
    /// Fills the cookie import field with a file chosen by the user.
    ///
    /// The picker only produces a path; parsing and storage happen in the core,
    /// which keeps the desktop application free of cookie format knowledge.
    /// </summary>
    private async void OnBrowseCookies(object? sender, RoutedEventArgs e)
    {
        var top = TopLevel.GetTopLevel(this);
        if (top is null)
        {
            return;
        }
        var files = await top.StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            Title = Localizer.Instance["settings.cookies"],
            AllowMultiple = false,
            FileTypeFilter = CookieFileTypes,
        });
        if (files.Count > 0 && DataContext is SettingsViewModel viewModel)
        {
            viewModel.NewCookiePath = files[0].Path.LocalPath;
        }
    }

    /// <summary>
    /// Selects the only output folder chosen by the user.
    ///
    /// The folder picker is the only way to change it: the page never accepts a
    /// typed path, so the folder always points at a directory the user selected.
    /// </summary>
    private async void OnBrowseOutputRoot(object? sender, RoutedEventArgs e)
    {
        var top = TopLevel.GetTopLevel(this);
        if (top is null)
        {
            return;
        }
        var folders = await top.StorageProvider.OpenFolderPickerAsync(new FolderPickerOpenOptions
        {
            Title = Localizer.Instance["settings.output_root"],
            AllowMultiple = false,
        });
        if (folders.Count > 0 && DataContext is SettingsViewModel viewModel)
        {
            await viewModel.ChangeOutputRootCommand.ExecuteAsync(folders[0].Path.LocalPath);
        }
    }
}
