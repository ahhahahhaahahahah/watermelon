using Avalonia.Data;
using Avalonia.Markup.Xaml;
using Avalonia.Markup.Xaml.MarkupExtensions;

namespace Watermelon.Desktop.Localization;

/// <summary>
/// XAML markup extension for localized text: <c>{loc:Loc add.title}</c>.
///
/// It binds to the localizer indexer, so the text updates when the language
/// changes without rebuilding the view.
/// </summary>
public sealed class LocExtension : MarkupExtension
{
    public LocExtension()
    {
        Key = string.Empty;
    }

    public LocExtension(string key)
    {
        Key = key;
    }

    public string Key { get; set; }

    public override object ProvideValue(IServiceProvider serviceProvider)
    {
        return new ReflectionBindingExtension($"[{Key}]")
        {
            Source = Localizer.Instance,
            Mode = BindingMode.OneWay,
        }.ProvideValue(serviceProvider);
    }
}
