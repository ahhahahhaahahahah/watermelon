using CommunityToolkit.Mvvm.ComponentModel;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.Models;

/// <summary>Observable toolchain row.</summary>
public sealed partial class ToolchainRow : ObservableObject
{
    [ObservableProperty]
    private string _health = string.Empty;

    [ObservableProperty]
    private bool _active;

    [ObservableProperty]
    private string _capabilities = string.Empty;

    public ToolchainRow(ToolchainDto dto)
    {
        SetId = dto.SetId;
        InstalledAt = dto.InstalledAt;
        Health = dto.Health;
        Active = dto.Active;
        Capabilities = string.Join(", ", dto.Capabilities);
        Components = dto.Components.ToList();
    }

    public string SetId { get; }

    public string InstalledAt { get; }

    public List<ToolchainComponentDto> Components { get; }

    public string VersionLabel => Components.Count == 0
        ? SetId
        : string.Join("  ·  ", Components.Take(4).Select(component => $"{component.ComponentId} {component.Version}"));

    public string LicenseLabel => string.Join(
        Environment.NewLine,
        Components
            .Where(component => !string.IsNullOrEmpty(component.License))
            .Select(component => $"{component.ComponentId}: {component.License}"));

    public void Update(ToolchainDto dto)
    {
        Health = dto.Health;
        Active = dto.Active;
        Capabilities = string.Join(", ", dto.Capabilities);
        OnPropertyChanged(nameof(VersionLabel));
    }
}
