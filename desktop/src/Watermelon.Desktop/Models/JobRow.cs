using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>
/// Observable queue row for an admitted job whose source is still resolving or
/// whose resolution failed before any task could be materialized.
///
/// The row keeps the job visible from the moment the download button is pressed.
/// Once the first task arrives the job is represented by its task cards and the
/// row disappears.
/// </summary>
public sealed partial class JobRow : ObservableObject
{
    private string _errorCode = string.Empty;
    private string _errorDetail = string.Empty;

    [ObservableProperty]
    private string _title = string.Empty;

    [ObservableProperty]
    private string _state = "probing";

    [ObservableProperty]
    private string _errorMessage = string.Empty;

    public JobRow(JobDto dto)
    {
        Id = dto.Id;
        Update(dto);
    }

    public string Id { get; }

    /// <summary>Translated state of the source resolution.</summary>
    public string StateLabel => State switch
    {
        "probing" => Localizer.Instance["queue.state.probing"],
        "queued" => Localizer.Instance["queue.state.queued"],
        "failed" => Localizer.Instance["queue.state.failed"],
        "canceled" => Localizer.Instance["queue.state.canceled"],
        _ => State,
    };

    /// <summary>True while the row has no finished result and still needs work.</summary>
    public bool IsResolving => State is "probing" or "queued";

    /// <summary>Tooltip of the row action.</summary>
    public string RemoveTip => State == "failed"
        ? Localizer.Instance["downloads.remove"]
        : Localizer.Instance["downloads.cancel"];

    public void Update(JobDto dto)
    {
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.Source : dto.Title;
        State = dto.State;
        _errorCode = dto.Error?.Code ?? string.Empty;
        _errorDetail = dto.Error?.Message ?? string.Empty;
        ErrorMessage = _errorCode.Length == 0
            ? string.Empty
            : Services.ErrorMessage.ForCode(_errorCode, _errorDetail);
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(IsResolving));
        OnPropertyChanged(nameof(RemoveTip));
    }

    public void RefreshLocalization()
    {
        if (_errorCode.Length > 0)
        {
            ErrorMessage = Services.ErrorMessage.ForCode(_errorCode, _errorDetail);
        }
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(RemoveTip));
    }
}
