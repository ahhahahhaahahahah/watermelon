using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>Immutable library row with a resolved primary path.</summary>
public sealed class LibraryRow
{
    public LibraryRow(LibraryEntryDto dto)
    {
        Id = dto.Id;
        Title = string.IsNullOrWhiteSpace(dto.Title) ? dto.SourceUrl : dto.Title;
        Uploader = dto.Uploader;
        SourceUrl = dto.SourceUrl;
        EngineId = dto.EngineId;
        CreatedAt = Formatters.Date(dto.CreatedAt);
        Duration = dto.HasDuration ? Formatters.Length(dto.DurationSeconds) : string.Empty;
        PrimaryPath = dto.Artifacts
            .FirstOrDefault(artifact => artifact.Kind is "video" or "audio")?.AbsolutePath
            ?? dto.Artifacts.FirstOrDefault()?.AbsolutePath
            ?? string.Empty;
        ArtifactCount = (uint)dto.Artifacts.Count;
        SizeBytes = dto.Artifacts.Aggregate(0UL, (sum, artifact) => sum + artifact.SizeBytes);
        ThumbnailPath = dto.ThumbnailPath;
    }

    public string Id { get; }

    public string Title { get; }

    public string Uploader { get; }

    public string SourceUrl { get; }

    public string EngineId { get; }

    public string CreatedAt { get; }

    public string Duration { get; }

    public string PrimaryPath { get; }

    public uint ArtifactCount { get; }

    public ulong SizeBytes { get; }

    public string ThumbnailPath { get; }

    public string SizeLabel => Formatters.Bytes(SizeBytes);

    public string Subtitle => string.IsNullOrWhiteSpace(Uploader)
        ? $"{CreatedAt}  ·  {SizeLabel}"
        : $"{Uploader}  ·  {CreatedAt}  ·  {SizeLabel}";
}
