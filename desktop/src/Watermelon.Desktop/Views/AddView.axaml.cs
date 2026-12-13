using System.ComponentModel;
using Avalonia.Controls;
using Avalonia.Input;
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
/// The view also owns the Enter key: the view model decides which action the
/// key means, because that decision depends on whether the options card is open.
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
            target = Math.Max(0, (available - content) / 2 - ContentPanel.Spacing);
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
    /// Sends Enter to the action the composer currently offers.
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
}
