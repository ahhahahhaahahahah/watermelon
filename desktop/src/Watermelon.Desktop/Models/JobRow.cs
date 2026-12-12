using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>
/// Observable job row. The UI mutates these wrappers from events; the wire DTO
/// stays immutable.
/// </summary>
public sealed partial class JobRow : ObservableObject
{
    [ObservableProperty]
    private string _state = "queued";

    [ObservableProperty]
    private ulong _completedTasks;

    [ObservableProperty]
    private ulong _failedTasks;

    [ObservableProperty]
    private double _progress;

    [ObservableProperty]
    private string _speed = "-";

    [ObservableProperty]
    private string _eta = "-";

    public JobRow(JobDto dto)
    {
        Id = dto.Id;
        SourceUrl = dto.SourceUrl;
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.SourceUrl : dto.Title;
        EngineId = dto.EngineId;
        Total = dto.ManifestTotal;
        CreatedAt = dto.CreatedAt;
        ErrorCode = dto.Error?.Code ?? string.Empty;
        ErrorMessage = dto.Error?.Message ?? string.Empty;
        Update(dto);
    }

    public string Id { get; }

    public string SourceUrl { get; }

    public string Title { get; }

    public string EngineId { get; }

    public ulong Total { get; }

    public string CreatedAt { get; }

    public string ErrorCode { get; }

    public string ErrorMessage { get; }

    public ObservableCollection<TaskRow> Tasks { get; } = new();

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

    public string ProgressLabel => Total == 0
        ? "-"
        : $"{CompletedTasks}/{Total}";

    public bool IsActive => State is "queued" or "running" or "paused" or "interrupted";

    /// <summary>Refreshes computed labels after a language change.</summary>
    public void RefreshLocalization()
    {
        OnPropertyChanged(string.Empty);
    }

    public void Update(JobDto dto)
    {
        State = dto.State;
        CompletedTasks = dto.CompletedTasks;
        FailedTasks = dto.FailedTasks;
        Progress = Formatters.Percent(dto.CompletedTasks + dto.FailedTasks, dto.ManifestTotal);
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(ProgressLabel));
        OnPropertyChanged(nameof(IsActive));
    }

    public void UpdateProgress(JobProgressDto progress)
    {
        CompletedTasks = progress.CompletedTasks;
        FailedTasks = progress.FailedTasks;
        Progress = Formatters.Percent(
            progress.CompletedTasks + progress.FailedTasks,
            progress.TotalTasks == 0 ? Total : progress.TotalTasks);
        Speed = Formatters.Speed(progress.SpeedBytesPerSecond);
        Eta = progress.HasEta ? Formatters.Duration(progress.EtaSeconds) : "-";
        OnPropertyChanged(nameof(ProgressLabel));
    }
}
