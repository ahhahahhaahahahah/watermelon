using CommunityToolkit.Mvvm.ComponentModel;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// A selectable settings value with a localized label.
///
/// The value is what the core stores; the label is what the user reads. Keeping
/// them apart lets a language change relabel the list without changing the
/// selection.
/// </summary>
public sealed partial class SettingOption : ObservableObject
{
    [ObservableProperty]
    private string _label;

    public SettingOption(string value, string label)
    {
        Value = value;
        _label = label;
    }

    public string Value { get; }
}
