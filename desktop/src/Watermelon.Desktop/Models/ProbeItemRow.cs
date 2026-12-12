using CommunityToolkit.Mvvm.ComponentModel;

namespace Watermelon.Desktop.Models;

/// <summary>Selectable probe result row.</summary>
public sealed partial class ProbeItemRow : ObservableObject
{
    [ObservableProperty]
    private bool _isSelected = true;

    public ProbeItemRow(Watermelon.Ipc.V1.ProbeItemDto dto)
    {
        Index = dto.Index;
        SourceId = dto.SourceId;
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.Url : dto.Title;
        Uploader = dto.Uploader;
        Duration = dto.HasDuration
            ? Watermelon.Desktop.Services.Formatters.Length(dto.DurationSeconds)
            : string.Empty;
        ThumbnailUrl = dto.ThumbnailUrl;
        AlreadyDownloaded = dto.AlreadyDownloaded;
        Url = dto.Url;
    }

    public uint Index { get; }

    public string SourceId { get; }

    public string Title { get; }

    public string Uploader { get; }

    public string Duration { get; }

    public string ThumbnailUrl { get; }

    public bool AlreadyDownloaded { get; }

    public string Url { get; }

    public string Subtitle
    {
        get
        {
            var parts = new List<string>();
            if (!string.IsNullOrWhiteSpace(Uploader))
            {
                parts.Add(Uploader);
            }
            if (!string.IsNullOrWhiteSpace(Duration))
            {
                parts.Add(Duration);
            }
            if (AlreadyDownloaded)
            {
                parts.Add(Localization.Localizer.Instance["add.already_in_library"]);
            }
            return string.Join("  ·  ", parts);
        }
    }

    /// <summary>Refreshes computed labels after a language change.</summary>
    public void RefreshLocalization()
    {
        OnPropertyChanged(nameof(Subtitle));
    }
}
