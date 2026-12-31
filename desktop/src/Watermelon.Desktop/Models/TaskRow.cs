using Avalonia.Media.Imaging;
using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>
/// Observable task card.
///
/// One card renders one item: an entry of a playlist or a single video. The row
/// owns every label the downloads section shows and loads its preview once per
/// path. The bitmap is owned by the row and disposed with it, so a removed card
/// never leaves an image in memory or hands a disposed bitmap to another card.
/// </summary>
public sealed partial class TaskRow : ObservableObject, IDisposable
{
    private static readonly SemaphoreSlim PreviewGate = new(4, 4);

    private ulong _speedBytesPerSecond;
    private ulong _etaSeconds;
    private bool _hasEta;
    private string _errorCode = string.Empty;
    private string _errorDetail = string.Empty;
    private string _requestedPreview = string.Empty;
    private bool _previewFailed;
    private bool _disposed;

    [ObservableProperty]
    private string _title = string.Empty;

    [ObservableProperty]
    private string _state = "pending";

    [ObservableProperty]
    private string _errorMessage = string.Empty;

    [ObservableProperty]
    private double _progress;

    [ObservableProperty]
    private bool _isProgressIndeterminate;

    [ObservableProperty]
    private string _liveDetail = string.Empty;

    [ObservableProperty]
    private bool _previewReady;

    [ObservableProperty]
    private string _thumbnailPath = string.Empty;

    [ObservableProperty]
    private string _libraryEntryId = string.Empty;

    [ObservableProperty]
    private string _primaryPath = string.Empty;

    [ObservableProperty]
    private Bitmap? _preview;

    public TaskRow(TaskDto dto)
    {
        Id = dto.Id;
        JobId = dto.JobId;
        Index = dto.Index;
        Update(dto);
    }

    public string Id { get; }

    public string JobId { get; }

    public uint Index { get; }

    /// <summary>True when the preview image is decoded and ready to draw.</summary>
    public bool HasPreview => Preview is not null;

    /// <summary>True when the attempt finished without an image.</summary>
    public bool ShowPlaceholder => PreviewReady && Preview is null
        && (string.IsNullOrEmpty(ThumbnailPath) || _previewFailed);

    /// <summary>Open, reveal and drag act on a finished file only.</summary>
    public bool CanOpen => State == "completed"
        && !string.IsNullOrEmpty(LibraryEntryId)
        && !string.IsNullOrEmpty(PrimaryPath);

    public bool CanReveal => CanOpen;

    public bool CanDrag => CanOpen;

    public string StateLabel => State switch
    {
        "pending" => Localizer.Instance["queue.state.queued"],
        "queued" => Localizer.Instance["queue.state.queued"],
        "running" => Localizer.Instance["queue.state.running"],
        "finalizing" => Localizer.Instance["queue.state.finalizing"],
        "completed" => Localizer.Instance["queue.state.completed"],
        "completed_with_errors" => Localizer.Instance["queue.state.completed_with_errors"],
        "failed" => Localizer.Instance["queue.state.failed"],
        "canceled" => Localizer.Instance["queue.state.canceled"],
        "paused" => Localizer.Instance["queue.state.paused"],
        "interrupted" => Localizer.Instance["queue.state.interrupted"],
        "skipped" => Localizer.Instance["queue.state.skipped"],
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
    public bool ShowProgress => State is "running" or "finalizing" or "paused" or "interrupted";

    public bool CanPause => State is "pending" or "queued" or "running" or "finalizing";

    public bool CanResume => State is "paused" or "interrupted" or "failed" or "completed_with_errors";

    /// <summary>
    /// Tooltip of the row action.
    ///
    /// An active row is cancelled: the core stops the runner and discards the
    /// partial files. A finished row is only removed from the list, because the
    /// downloaded file and its library record are a result the user keeps.
    /// </summary>
    public string RemoveTip => State is "pending" or "queued" or "running" or "finalizing"
        or "paused" or "interrupted"
        ? Localizer.Instance["downloads.cancel"]
        : Localizer.Instance["downloads.remove"];

    public void Update(TaskDto dto)
    {
        if (_disposed)
        {
            return;
        }
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.Url : dto.Title;
        State = dto.State;
        PreviewReady = dto.PreviewReady;
        if (!string.IsNullOrEmpty(dto.LibraryEntryId))
        {
            LibraryEntryId = dto.LibraryEntryId;
            PrimaryPath = dto.PrimaryPath;
        }
        else if (!string.IsNullOrEmpty(dto.PrimaryPath))
        {
            PrimaryPath = dto.PrimaryPath;
        }
        _errorCode = dto.Error?.Code ?? string.Empty;
        _errorDetail = dto.Error?.Message ?? string.Empty;
        ErrorMessage = _errorCode.Length == 0
            ? string.Empty
            : Services.ErrorMessage.ForCode(_errorCode, _errorDetail);
        if (!string.Equals(ThumbnailPath, dto.ThumbnailPath, StringComparison.OrdinalIgnoreCase))
        {
            ThumbnailPath = dto.ThumbnailPath;
            _requestedPreview = dto.ThumbnailPath;
            _ = LoadPreviewAsync(dto.ThumbnailPath);
        }
        NotifyComputed();
    }

    /// <summary>Records the library entry that owns the finished file.</summary>
    public void SetLibrary(string entryId, string primaryPath)
    {
        if (_disposed)
        {
            return;
        }
        LibraryEntryId = entryId;
        // An entry without a resolved path must clear the previous one. Keeping
        // a stale path would let the card open a file that belongs to another
        // download.
        PrimaryPath = primaryPath;
        NotifyComputed();
    }

    public void UpdateProgress(TaskProgressDto progress)
    {
        if (_disposed)
        {
            return;
        }
        ApplyProgress(progress);
        NotifyComputed();
    }

    private void ApplyProgress(TaskProgressDto? progress)
    {
        if (progress is null)
        {
            return;
        }
        if (progress.TotalBytes > 0)
        {
            Progress = Formatters.Percent(progress.DownloadedBytes, progress.TotalBytes);
            IsProgressIndeterminate = false;
        }
        else
        {
            // A transfer without a known size cannot show a ratio. The bar turns
            // indeterminate instead of showing the position of the item in the
            // playlist, which is not a transfer result.
            Progress = 0;
            IsProgressIndeterminate = true;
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

    /// <summary>
    /// Decodes a preview image once per path.
    ///
    /// The bytes are read on a worker thread and decoded on the UI thread: a
    /// bitmap is an interface object, and a large playlist must not decode every
    /// image at once. The gate bounds how many files are read in parallel.
    /// </summary>
    private async Task LoadPreviewAsync(string path)
    {
        if (string.IsNullOrEmpty(path))
        {
            ReplacePreview(null, false);
            NotifyPreview();
            return;
        }
        byte[]? bytes = null;
        await PreviewGate.WaitAsync();
        try
        {
            bytes = await Task.Run(() =>
            {
                try
                {
                    return File.ReadAllBytes(path);
                }
                catch (Exception)
                {
                    return null;
                }
            });
        }
        finally
        {
            PreviewGate.Release();
        }
        if (_disposed || !string.Equals(path, _requestedPreview, StringComparison.OrdinalIgnoreCase))
        {
            return;
        }
        Bitmap? bitmap = null;
        if (bytes is not null)
        {
            try
            {
                bitmap = new Bitmap(new MemoryStream(bytes));
            }
            catch (Exception)
            {
                bitmap = null;
            }
        }
        ReplacePreview(bitmap, bitmap is null);
        NotifyPreview();
    }

    /// <summary>Replaces the owned bitmap and releases the previous one.</summary>
    private void ReplacePreview(Bitmap? bitmap, bool failed)
    {
        var previous = Preview;
        Preview = bitmap;
        _previewFailed = failed;
        if (previous is not null && !ReferenceEquals(previous, bitmap))
        {
            previous.Dispose();
        }
    }

    private void NotifyPreview()
    {
        OnPropertyChanged(nameof(HasPreview));
        OnPropertyChanged(nameof(ShowPlaceholder));
    }

    private void NotifyComputed()
    {
        OnPropertyChanged(nameof(StateLabel));
        OnPropertyChanged(nameof(ShowLiveDetail));
        OnPropertyChanged(nameof(ShowProgress));
        OnPropertyChanged(nameof(CanPause));
        OnPropertyChanged(nameof(CanResume));
        OnPropertyChanged(nameof(RemoveTip));
        OnPropertyChanged(nameof(CanOpen));
        OnPropertyChanged(nameof(CanReveal));
        OnPropertyChanged(nameof(CanDrag));
        OnPropertyChanged(nameof(ShowPlaceholder));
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

    public void Dispose()
    {
        if (_disposed)
        {
            return;
        }
        _disposed = true;
        _requestedPreview = string.Empty;
        ReplacePreview(null, false);
    }
}
