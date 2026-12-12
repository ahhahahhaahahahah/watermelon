using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>Observable task row with live progress.</summary>
public sealed partial class TaskRow : ObservableObject
{
    [ObservableProperty]
    private string _state = "pending";

    [ObservableProperty]
    private double _progress;

    [ObservableProperty]
    private string _detail = string.Empty;

    [ObservableProperty]
    private string _size = "-";

    public TaskRow(TaskDto dto)
    {
        Id = dto.Id;
        JobId = dto.JobId;
        Index = dto.Index;
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.Url : dto.Title;
        Url = dto.Url;
        Host = dto.Host;
        ErrorCode = dto.Error?.Code ?? string.Empty;
        ErrorMessage = dto.Error?.Message ?? string.Empty;
        if (dto.SizeBytes > 0)
        {
            Size = Formatters.Bytes(dto.SizeBytes);
        }
        State = dto.State;
    }

    public string Id { get; }

    public string JobId { get; }

    public uint Index { get; }

    public string Title { get; }

    public string Url { get; }

    public string Host { get; }

    public string ErrorCode { get; }

    public string ErrorMessage { get; }

    public string StateLabel => State switch
    {
        "pending" => Localizer.Instance["queue.state.pending"],
        "running" => Localizer.Instance["queue.state.running"],
        "finalizing" => Localizer.Instance["queue.state.finalizing"],
        "completed" => Localizer.Instance["queue.state.completed"],
        "failed" => Localizer.Instance["queue.state.failed"],
        "paused" => Localizer.Instance["queue.state.paused"],
        "canceling" => Localizer.Instance["queue.state.canceling"],
        "canceled" => Localizer.Instance["queue.state.canceled"],
        "interrupted" => Localizer.Instance["queue.state.interrupted"],
        "skipped" => Localizer.Instance["queue.state.skipped"],
        _ => State,
    };

    public void Update(TaskDto dto)
    {
        State = dto.State;
        if (dto.SizeBytes > 0)
        {
            Size = Formatters.Bytes(dto.SizeBytes);
        }
        OnPropertyChanged(nameof(StateLabel));
    }

    /// <summary>Refreshes computed labels after a language change.</summary>
    public void RefreshLocalization()
    {
        OnPropertyChanged(nameof(StateLabel));
    }

    public void UpdateProgress(TaskProgressDto progress)
    {
        if (progress.HasTotal && progress.TotalBytes > 0)
        {
            Progress = Formatters.Percent(progress.DownloadedBytes, progress.TotalBytes);
            var estimate = progress.TotalIsEstimate ? "~" : string.Empty;
            Detail = $"{Formatters.Bytes(progress.DownloadedBytes)} / {estimate}{Formatters.Bytes(progress.TotalBytes)}";
        }
        else if (progress.DownloadedBytes > 0)
        {
            Progress = 0;
            Detail = Formatters.Bytes(progress.DownloadedBytes);
        }
        if (!string.IsNullOrEmpty(progress.Message))
        {
            Detail = progress.Message;
        }
    }
}
