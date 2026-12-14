using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>
/// Stable cookie jar row.
///
/// Rows are reconciled by id instead of rebuilding the collection, so the button
/// under the pointer keeps its visual tree and its press animation.
/// </summary>
public sealed partial class CookieJarRow : ObservableObject
{
    [ObservableProperty]
    private string _source = string.Empty;

    [ObservableProperty]
    private uint _cookieCount;

    [ObservableProperty]
    private bool _isActive;

    [ObservableProperty]
    private bool _usable;

    public CookieJarRow(CookieJarDto dto)
    {
        Id = dto.Id;
        Update(dto);
    }

    public string Id { get; }

    public string CookieLabel => Localizer.Instance.Format("settings.cookies_count", CookieCount);

    public void Update(CookieJarDto dto)
    {
        Source = dto.Source;
        CookieCount = dto.CookieCount;
        IsActive = dto.Active;
        Usable = dto.Usable;
        OnPropertyChanged(nameof(CookieLabel));
    }

    /// <summary>Refreshes the localized cookie count label.</summary>
    public void RefreshLocalization()
    {
        OnPropertyChanged(nameof(CookieLabel));
    }
}
