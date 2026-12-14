using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Download parameters.
///
/// The card owns the defaults every download uses: the height cap, the audio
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

    [ObservableProperty]
    private bool _isOpen;

    [ObservableProperty]
    private bool _heightCap;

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

    /// <summary>Heights the core accepts, highest first.</summary>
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
            HeightCap = settings.QuickDownloadHeightCap;
            AudioOnly = settings.QuickDownloadAudioOnly;
            RemoveAds = settings.QuickDownloadRemoveAds;
            SelectHeight(settings.QuickDownloadHeight);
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
            var heights = catalog.VideoHeights
                .Where(height => height > 0)
                .Select(height => new SettingOption(
                    height.ToString(CultureInfo.InvariantCulture),
                    $"{height}p"))
                .ToList();
            if (!heights
                .Select(option => option.Value)
                .SequenceEqual(Heights.Select(option => option.Value)))
            {
                var current = SelectedHeight?.Value;
                Heights.Clear();
                foreach (var option in heights)
                {
                    Heights.Add(option);
                }
                SelectedHeight = Heights.FirstOrDefault(option => option.Value == current)
                    ?? Heights.FirstOrDefault();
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

    partial void OnHeightCapChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadHeightCap = value });
    }

    partial void OnRemoveAdsChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadRemoveAds = value });
    }

    partial void OnSelectedHeightChanged(SettingOption? value)
    {
        if (_applying
            || value is null
            || !uint.TryParse(value.Value, out var height))
        {
            return;
        }
        _ = _writer.SaveAsync(new SettingsPatch { QuickDownloadHeight = height });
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
        if (Heights.Count > 0)
        {
            SelectedHeight ??= Heights[0];
        }
        base.RefreshLocalization();
    }

    private void SelectHeight(uint height)
    {
        if (height == 0)
        {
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
