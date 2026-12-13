using CommunityToolkit.Mvvm.ComponentModel;

namespace Watermelon.Desktop.ViewModels;

/// <summary>Base class for page view models.</summary>
public abstract class ViewModelBase : ObservableObject
{
    /// <summary>Refreshes every computed label after a language change.</summary>
    public virtual void RefreshLocalization()
    {
        OnPropertyChanged(string.Empty);
    }
}
