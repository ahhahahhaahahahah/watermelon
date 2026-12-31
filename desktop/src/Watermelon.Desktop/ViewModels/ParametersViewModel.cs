using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Download parameters.
///
/// The card owns the defaults every download uses: the height ceiling, the audio
/// mode and format, sponsor removal and the output folder. Every control writes
/// its value to the core immediately, so the next download starts with the
/// current choice without a save button and the core stays the only source of
/// truth. The folder is a single button because the picker is the only way to
/// change it.
/// </summary>
public sealed partial class ParametersViewModel : ViewModelBase, IDisposable
{
    private readonly CoreHostService _host;
    private readonly SettingsWriter _writer;
    private bool _applying;

    /// <summary>
    /// Value of the list entry that keeps the best stream.
    ///
    /// A concrete height is stored as its number, so the sentinel can never
    /// collide with a height.
    /// </summary>
    private const string MaximumValue = "best";

    [ObservableProperty]
    private bool _isOpen;

    [ObservableProperty]
    private SettingOption? _selectedHeight;

    [ObservableProperty]
    private bool _audioOnly;

    [ObservableProperty]
    private string _audioFormat = string.Empty;

    [ObservableProperty]
    private bool _removeAds;

    [ObservableProperty]
    private string _outputRootPath = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    public ParametersViewModel(CoreHostService host)
    {
        _host = host;
        _writer = new SettingsWriter(host, Apply, SetError, ReloadAsync);
    }

    /// <summary>
    /// Quality choices: the maximum entry followed by the heights the core
    /// accepts, highest first.
    /// </summary>
    public ObservableCollection<SettingOption> Heights { get; } = new();

    /// <summary>Audio formats the core accepts, in display order.</summary>
    public ObservableCollection<string> AudioFormats { get; } = new();

    /// <summary>True while the height selector describes the download.</summary>
    public bool ShowHeight => !AudioOnly;

    /// <summary>Applies a settings snapshot received from the core.</summary>
    public void Apply(SettingsDto settings)
    {
        _applying = true;
        try
        {
            AudioOnly = settings.QuickDownloadAudioOnly;
            RemoveAds = settings.QuickDownloadRemoveAds;
            SelectHeight(settings.QuickDownloadHeightCap ? settings.QuickDownloadHeight : 0);
            SelectAudioFormat(settings.QuickDownloadAudioFormat);
        }
        finally
        {
            _applying = false;
        }
    }

    /// <summary>
    /// Publishes the choices the core accepts.
    ///
    /// The lists come from the core, so a new audio format or height reaches the
    /// card without a client change. The current choice survives a rebuild.
    /// </summary>
    public void ApplyOptionsCatalog(DownloadOptionsCatalogDto? catalog)
    {
        if (catalog is null)
        {
            return;
        }
        _applying = true;
        try
        {
            var formats = catalog.AudioFormats
                .Where(value => !string.IsNullOrWhiteSpace(value))
                .ToList();
            if (!formats.SequenceEqual(AudioFormats))
            {
                AudioFormats.Clear();
                foreach (var format in formats)
                {
                    AudioFormats.Add(format);
                }
            }
            if (!AudioFormats.Contains(AudioFormat))
            {
                AudioFormat = AudioFormats.Contains(catalog.DefaultAudioFormat)
                    ? catalog.DefaultAudioFormat
                    : AudioFormats.FirstOrDefault() ?? string.Empty;
            }
            var current = SelectedHeight?.Value ?? MaximumValue;
            var options = new List<SettingOption>
            {
                new(MaximumValue, Localizer.Instance["parameters.maximum"]),
            };
            var heights = catalog.VideoHeights
                .Where(height => height > 0)
                .ToList();
            // A stored height can come from a client that used a custom value.
            // Keeping it in the list preserves the user's current choice even
            // when it is outside the common catalog.
            if (current != MaximumValue
                && uint.TryParse(current, NumberStyles.None, CultureInfo.InvariantCulture, out var selected)
                && selected > 0
                && !heights.Contains(selected))
            {
                heights.Add(selected);
            }
            heights.Sort((left, right) => right.CompareTo(left));
            options.AddRange(heights.Select(height => new SettingOption(
                height.ToString(CultureInfo.InvariantCulture),
                $"{height}p")));
            if (!options
                .Select(option => option.Value)
                .SequenceEqual(Heights.Select(option => option.Value)))
            {
                Heights.Clear();
                foreach (var option in options)
                {
                    Heights.Add(option);
                }
                // The list always carries the maximum entry, so the fallback is
                // the first choice rather than an empty selection.
                SelectedHeight = Heights.FirstOrDefault(option => option.Value == current)
                    ?? Heights[0];
            }
        }
        finally
        {
            _applying = false;
        }
    }

    /// <summary>Applies the output folder carried by a snapshot.</summary>
    public void ApplyOutputRoot(OutputRootDto? root)
    {
        OutputRootPath = root?.Path ?? string.Empty;
    }

    /// <summary>Loads the output folder shown under the controls.</summary>
    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        try
        {
            var response = await _host.CallAsync(Requests.OutputRoot(), cancellationToken);
            if (response.KindCase == Response.KindOneofCase.OutputRoot)
            {
                ApplyOutputRoot(response.OutputRoot);
            }
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    partial void OnAudioOnlyChanged(bool value)
    {
        OnPropertyChanged(nameof(ShowHeight));
        if (_applying)
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadAudioOnly = value });
    }

    partial void OnAudioFormatChanged(string value)
    {
        if (_applying || string.IsNullOrEmpty(value))
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadAudioFormat = value });
    }

    partial void OnRemoveAdsChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadRemoveAds = value });
    }

    /// <summary>
    /// Stores one quality choice.
    ///
    /// The list is one control, but the core keeps two fields: whether the
    /// height is capped and which height is the ceiling. The maximum entry
    /// clears the cap and leaves the stored height alone, so switching back to
    /// a concrete height restores the previous choice. A concrete height sends
    /// both fields in one patch, so the stored pair is never half updated.
    /// </summary>
    partial void OnSelectedHeightChanged(SettingOption? value)
    {
        if (_applying || value is null)
        {
            return;
        }
        if (value.Value == MaximumValue)
        {
            _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadHeightCap = false });
            return;
        }
        if (!uint.TryParse(value.Value, out var height))
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch
        {
            QuickDownloadHeightCap = true,
            QuickDownloadHeight = height,
        });
    }

    [RelayCommand]
    private void Toggle()
    {
        IsOpen = !IsOpen;
    }

    /// <summary>Selects the only output folder through the folder picker.</summary>
    [RelayCommand]
    private async Task ChangeOutputRootAsync(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return;
        }
        Error = string.Empty;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.SetOutputRoot(path), CancellationToken.None));
            if (response.KindCase == Response.KindOneofCase.OutputRoot)
            {
                ApplyOutputRoot(response.OutputRoot);
            }
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    public override void RefreshLocalization()
    {
        var maximum = Heights.FirstOrDefault(option => option.Value == MaximumValue);
        if (maximum is not null)
        {
            maximum.Label = Localizer.Instance["parameters.maximum"];
        }
        if (Heights.Count > 0)
        {
            SelectedHeight ??= Heights[0];
        }
        base.RefreshLocalization();
    }

    /// <summary>
    /// Selects the maximum entry or a concrete height.
    ///
    /// A zero height means the download keeps the best stream the source
    /// offers, which the list shows as the maximum entry.
    /// </summary>
    private void SelectHeight(uint height)
    {
        if (height == 0)
        {
            SelectedHeight = Heights.FirstOrDefault(option => option.Value == MaximumValue);
            return;
        }
        var value = height.ToString(CultureInfo.InvariantCulture);
        var option = Heights.FirstOrDefault(item => item.Value == value);
        if (option is null)
        {
            option = new SettingOption(value, $"{value}p");
            Heights.Add(option);
        }
        SelectedHeight = option;
    }

    private void SelectAudioFormat(string value)
    {
        if (!string.IsNullOrEmpty(value) && !AudioFormats.Contains(value))
        {
            AudioFormats.Add(value);
        }
        AudioFormat = AudioFormats.Contains(value)
            ? value
            : AudioFormats.FirstOrDefault() ?? value;
    }

    /// <summary>
    /// Reloads the stored settings after a rejected patch.
    ///
    /// A newer patch may already be queued, so the writer skips this reload when
    /// the write generation moved on.
    /// </summary>
    private async Task ReloadAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Settings(), CancellationToken.None));
            if (response.KindCase == Response.KindOneofCase.Settings)
            {
                await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(
                    () => Apply(response.Settings));
            }
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    private void SetError(Exception error)
    {
        Error = ErrorMessage.Describe(error);
    }

    public void Dispose()
    {
        _writer.Dispose();
    }
}
