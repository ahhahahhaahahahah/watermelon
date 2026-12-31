using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Platform.Storage;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.ViewModels;

namespace Watermelon.Desktop.Views;

/// <summary>
/// Add page view.
///
/// The view owns the measured spacer that centers the composer. It recomputes
/// the spacer from the actual layout of the other children, so the composer
/// returns to the middle as soon as the last card or download disappears. The
/// view model only reports whether the composer is alone; pixels and the
/// transition stay in the presentation layer.
///
/// The view also owns the Enter key and the output folder picker: the key means
/// the download, and the folder is a path the user selects in the system dialog.
/// </summary>
public partial class AddView : UserControl
{
    public AddView()
    {
        InitializeComponent();
        ContentPanel.LayoutUpdated += (_, _) => UpdateOffset();
        SizeChanged += (_, _) => UpdateOffset();
        DataContextChanged += (_, _) => UpdateOffset();
    }

    private void UpdateOffset()
    {
        if (DataContext is not AddViewModel viewModel)
        {
            ComposerSpacer.Height = 0;
            return;
        }

        var target = 0.0;
        if (viewModel.IsComposerCentered && Bounds.Height > 0)
        {
            var content = ContentHeight();
            var margin = ContentPanel.Margin;
            var available = Bounds.Height - margin.Top - margin.Bottom;
            // The spacer itself is a child of the stack, so one spacing follows
            // it before the first visible element. Removing half of the real
            // free space keeps the top and bottom gaps equal.
            target = Math.Max(0, (available - content - ContentPanel.Spacing) / 2);
        }

        // The transition animates the height. Writing the same value again would
        // restart it on every layout pass, so only a real change is applied.
        if (Math.Abs(ComposerSpacer.Height - target) > 0.5)
        {
            ComposerSpacer.Height = target;
        }
    }

    /// <summary>Height of every child except the spacer, including gaps.</summary>
    private double ContentHeight()
    {
        var height = 0.0;
        var count = 0;
        foreach (var child in ContentPanel.Children)
        {
            if (ReferenceEquals(child, ComposerSpacer))
            {
                continue;
            }
            height += child.DesiredSize.Height;
            count++;
        }
        return height + ContentPanel.Spacing * Math.Max(0, count - 1);
    }

    /// <summary>
    /// Sends Enter to the download.
    ///
    /// The event is always marked handled, so a focused button cannot also
    /// receive the key and start a second request.
    /// </summary>
    private void OnUrlKeyDown(object? sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter || DataContext is not AddViewModel viewModel)
        {
            return;
        }
        if (viewModel.SubmitCommand.CanExecute(null))
        {
            viewModel.SubmitCommand.Execute(null);
        }
        e.Handled = true;
    }

    /// <summary>
    /// Selects the only output folder chosen by the user.
    ///
    /// The picker is the only way to change it: the card never accepts a typed
    /// path, so the folder always points at a directory the user selected.
    /// </summary>
    private async void OnBrowseOutputRoot(object? sender, RoutedEventArgs e)
    {
        var top = TopLevel.GetTopLevel(this);
        if (top is null || DataContext is not AddViewModel viewModel)
        {
            return;
        }
        try
        {
            var folders = await top.StorageProvider.OpenFolderPickerAsync(new FolderPickerOpenOptions
            {
                Title = Localizer.Instance["parameters.output_folder"],
                AllowMultiple = false,
            });
            if (folders.Count > 0 && !string.IsNullOrEmpty(folders[0].Path.LocalPath))
            {
                await viewModel.Parameters.ChangeOutputRootCommand.ExecuteAsync(
                    folders[0].Path.LocalPath);
            }
        }
        catch (Exception)
        {
            // The system picker can fail when the shell or a remote provider is
            // unavailable. The current folder stays selected and the card shows
            // the failure instead of terminating the window.
            viewModel.Parameters.Error = Localizer.Instance["error.output.invalid"];
        }
    }
}
