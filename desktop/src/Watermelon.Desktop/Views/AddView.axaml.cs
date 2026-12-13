using System.ComponentModel;
using Avalonia.Controls;
using Watermelon.Desktop.ViewModels;

namespace Watermelon.Desktop.Views;

/// <summary>
/// Add page view.
///
/// The view owns the measured spacer that centers the composer. The view model
/// only reports whether the page has other content; pixels and the transition
/// stay in the presentation layer.
/// </summary>
public partial class AddView : UserControl
{
    private INotifyPropertyChanged? _viewModel;

    public AddView()
    {
        InitializeComponent();
        DataContextChanged += (_, _) => AttachViewModel();
        SizeChanged += (_, _) => UpdateOffset();
    }

    private void AttachViewModel()
    {
        if (_viewModel is not null)
        {
            _viewModel.PropertyChanged -= OnViewModelPropertyChanged;
        }
        _viewModel = DataContext as INotifyPropertyChanged;
        if (_viewModel is not null)
        {
            _viewModel.PropertyChanged += OnViewModelPropertyChanged;
        }
        UpdateOffset();
    }

    private void OnViewModelPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (string.IsNullOrEmpty(e.PropertyName) || e.PropertyName == nameof(AddViewModel.IsComposerCentered))
        {
            UpdateOffset();
        }
    }

    private void UpdateOffset()
    {
        if (DataContext is not AddViewModel viewModel)
        {
            return;
        }
        if (!viewModel.IsComposerCentered || Bounds.Height <= 0)
        {
            ComposerSpacer.Height = 0;
            return;
        }
        var contentHeight = ContentPanel.DesiredSize.Height - ComposerSpacer.Height;
        ComposerSpacer.Height = Math.Max(0, (Bounds.Height - contentHeight) / 2);
    }
}
