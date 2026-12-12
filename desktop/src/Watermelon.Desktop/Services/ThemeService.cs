using Avalonia;
using Avalonia.Styling;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Applies the theme chosen by the user. The system mode follows the operating
/// system variant and updates when it changes.
/// </summary>
public sealed class ThemeService
{
    public void Apply(string theme)
    {
        if (Application.Current is null)
        {
            return;
        }
        Application.Current.RequestedThemeVariant = theme switch
        {
            "light" => ThemeVariant.Light,
            "dark" => ThemeVariant.Dark,
            _ => ThemeVariant.Default,
        };
    }
}
