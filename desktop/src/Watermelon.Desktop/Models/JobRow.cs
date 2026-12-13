using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>
/// Observable download row.
///
/// A row owns every label the downloads section renders. The aggregate progress
/// arrives with the job itself and with every scheduler tick, so the row never
/// asks the core for task detail.
/// </summary>
public sealed partial class JobRow : ObservableObject
{
    private ulong _speedBytesPerSecond;
    private ulong _etaSeconds;
    private bool _hasEta;
    private string _errorCode = string.Empty;
    private string _errorDetail = string.Empty;

    [ObservableProperty]
    private string _title = string.Empty;

    [ObservableProperty]
    private string _state = "queued";

    [ObservableProperty]
    private string _errorMessage = string.Empty;

    [ObservableProperty]
    private double _progress;

    [ObservableProperty]
    private string _liveDetail = string.Empty;

    public JobRow(JobDto dto)
    {
        Id = dto.Id;
        SourceUrl = dto.Source;
        Update(dto);
    }

    public string Id { get; }

    public string SourceUrl { get; }

    public string StateLabel => State switch
    {
        "draft" => Localizer.Instance["queue.state.draft"],
        "probing" => Localizer.Instance["queue.state.probing"],
        "ready" => Localizer.Instance["queue.state.ready"],
        "queued" => Localizer.Instance["queue.state.queued"],
        "running" => Localizer.Instance["queue.state.running"],
        "completed" => Localizer.Instance["queue.state.completed"],
        "completed_with_errors" => Localizer.Instance["queue.state.completed_with_errors"],
        "failed" => Localizer.Instance["queue.state.failed"],
        "canceled" => Localizer.Instance["queue.state.canceled"],
        "paused" => Localizer.Instance["queue.state.paused"],
        "interrupted" => Localizer.Instance["queue.state.interrupted"],
        _ => State,
    };

    /// <summary>True while the row reports live transfer information.</summary>
    public bool ShowLiveDetail => State == "running";

    /// <summary>
    /// Progress is meaningful only while work is in flight or stopped midway.
    ///
    /// A finished row shows the title and the state label alone, so a completed
    /// download never leaves a full progress bar or a stale speed behind.
    /// </summary>
    public bool ShowProgress => State is "running" or "paused" or "interrupted";

    public bool CanPause => State is "queued" or "running";

    public bool CanResume => State is "paused" or "interrupted" or "failed" or "completed_with_errors";

    /// <summary>
    /// Tooltip of the row action.
    ///
    /// An active row is cancelled: the core stops the runner and discards the
    /// partial files. A finished row is only removed from the list, because the
    /// downloaded file and its library record are a result the user keeps.
    /// </summary>
    public string RemoveTip => State is "queued" or "running" or "paused" or "interrupted"
        ? Localizer.Instance["downloads.cancel"]
        : Localizer.Instance["downloads.remove"];

    public void Update(JobDto dto)
    {
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.Source : dto.Title;
        State = dto.State;
        _errorCode = dto.Error?.Code ?? string.Empty;
        _errorDetail = dto.Error?.Message ?? string.Empty;
        ErrorMessage = _errorCode.Length == 0
            ? string.Empty
            : Services.ErrorMessage.ForCode(_errorCode, _errorDetail);
        ApplyProgress(dto.Progress);
        NotifyComputed();
    }

    public void UpdateProgress(JobProgressDto progress)
    {
        ApplyProgress(progress);
        NotifyComputed();
    }

    private void ApplyProgress(JobProgressDto? progress)
    {
        if (progress is null)
        {
            return;
        }
        if (progress.TotalBytes > 0)
        {
            Progress = Formatters.Percent(progress.DownloadedBytes, progress.TotalBytes);
        }
        else if (progress.TotalTasks > 0)
        {
            Progress = Formatters.Percent(
                progress.CompletedTasks + progress.FailedTasks,
                progress.TotalTasks);
        }
        _speedBytesPerSecond = progress.SpeedBytesPerSecond;
        _etaSeconds = progress.EtaSeconds;
        _hasEta = progress.HasEta;
        LiveDetail = BuildLiveDetail();
    }

    private string BuildLiveDetail()
    {
        var parts = new List<string>();
        if (_hasEta && _etaSeconds > 0)
        {
            parts.Add(Localizer.Instance.Format("downloads.eta", Formatters.Duration(_etaSeconds)));
        }
        if (_speedBytesPerSecond > 0)
        {
            parts.Add(Formatters.Speed(_speedBytesPerSecond));
        }
        return string.Join("  ·  ", parts);
    }

    private void NotifyComputed()
    {
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(ShowLiveDetail));
        OnPropertyChanged(nameof(ShowProgress));
        OnPropertyChanged(nameof(CanPause));
        OnPropertyChanged(nameof(CanResume));
        OnPropertyChanged(nameof(RemoveTip));
    }

    /// <summary>Refreshes computed labels after a language change.</summary>
    public void RefreshLocalization()
    {
        LiveDetail = BuildLiveDetail();
        if (_errorCode.Length > 0)
        {
            ErrorMessage = Services.ErrorMessage.ForCode(_errorCode, _errorDetail);
        }
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(RemoveTip));
    }
}
