using System.Collections.ObjectModel;
using System.ComponentModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Models;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Add page: quick download of the whole source or an explicit configuration
/// with item and quality selection.
///
/// A quick download is one core request; the core probes the URL and creates the
/// job itself. The configuration path keeps the probe id and never resends the
/// manifest. Only a probe started by this page can fill the item list.
///
/// The quality list is derived from the selected items. A height is offered only
/// when every selected item reports it, so one choice can never be unavailable
/// for an item of a mixed selection. The shared set is maintained incrementally
/// while a probe streams: a large playlist must not rescan every row for every
/// arriving item. A flat playlist entry carries no format metadata, so those
/// offer the abstract <c>best</c> choice.
/// </summary>
public sealed partial class AddViewModel : ViewModelBase, IDisposable
{
    private readonly CoreHostService _host;
    private string _probeId = string.Empty;
    private string _requestId = Guid.NewGuid().ToString("N");
    private string _quickRequestId = string.Empty;

    /// <summary>Heights shared by the selected items, highest first.</summary>
    private List<uint> _commonHeights = new();

    /// <summary>True when a selected item has no format metadata at all.</summary>
    private bool _commonUnknown;

    /// <summary>Number of selected items that contributed to the intersection.</summary>
    private int _commonContributors;

    /// <summary>Suppresses per-row recomputation during a bulk selection change.</summary>
    private bool _suspendQualityUpdates;

    [ObservableProperty]
    private string _url = string.Empty;

    [ObservableProperty]
    private bool _isInspecting;

    [ObservableProperty]
    private bool _isCreating;

    [ObservableProperty]
    private bool _isQuickStarting;

    [ObservableProperty]
    private bool _isAdvanced;

    [ObservableProperty]
    private string _title = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private string _selectedQuality = "best";

    [ObservableProperty]
    private string _audioFormat = string.Empty;

    [ObservableProperty]
    private bool _audioOnly;

    [ObservableProperty]
    private bool _removeAds;

    [ObservableProperty]
    private string _status = string.Empty;

    public AddViewModel(CoreHostService host)
    {
        _host = host;
        Downloads = new DownloadsViewModel(host);
        Downloads.PropertyChanged += OnDownloadsPropertyChanged;
    }

    public DownloadsViewModel Downloads { get; }

    public ObservableCollection<ProbeItemRow> Items { get; } = new();

    /// <summary>Qualities offered for the current selection, best first.</summary>
    public ObservableCollection<string> QualityOptions { get; } = new() { "best" };

    /// <summary>Audio formats the core accepts, in display order.</summary>
    public ObservableCollection<string> AudioFormats { get; } = new();

    /// <summary>True when the source produced more than one item to choose from.</summary>
    public bool ShowItems => IsAdvanced && Items.Count > 1;

    /// <summary>True after the user asked for explicit download options.</summary>
    public bool ShowQuality => IsAdvanced;

    /// <summary>Heading of the option card: a video height or an audio format.</summary>
    public string OptionsTitle => AudioOnly
        ? Localizer.Instance["add.audio_format"]
        : Localizer.Instance["add.quality"];

    public bool CanCreate =>
        IsAdvanced
        && Items.Any(item => item.IsSelected)
        && !IsCreating
        && !string.IsNullOrEmpty(_probeId)
        && (!AudioOnly || !string.IsNullOrEmpty(AudioFormat));

    /// <summary>True when the selection exposes no concrete heights.</summary>
    public bool ShowQualityHint => ShowQuality && QualityOptions.Count <= 1 && !AudioOnly;

    /// <summary>True while the composer is the only content on the page.</summary>
    public bool IsComposerCentered => !IsAdvanced && !Downloads.HasJobs;

    /// <summary>
    /// Publishes the audio formats the core accepts.
    ///
    /// The list is owned by the core, so a new format or a second engine reaches
    /// the desktop without a client change.
    /// </summary>
    public void ApplyOptionsCatalog(DownloadOptionsCatalogDto? catalog)
    {
        var formats = catalog is null
            ? new List<string>()
            : catalog.AudioFormats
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
        var preferred = catalog?.DefaultAudioFormat ?? string.Empty;
        if (string.IsNullOrEmpty(AudioFormat) || !AudioFormats.Contains(AudioFormat))
        {
            AudioFormat = AudioFormats.Contains(preferred)
                ? preferred
                : AudioFormats.FirstOrDefault() ?? string.Empty;
        }
        OnPropertyChanged(nameof(CanCreate));
    }

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        await Downloads.LoadAsync(cancellationToken);
        OnPropertyChanged(nameof(IsComposerCentered));
    }

    partial void OnIsAdvancedChanged(bool value)
    {
        OnPropertyChanged(nameof(ShowItems));
        OnPropertyChanged(nameof(ShowQuality));
        OnPropertyChanged(nameof(ShowQualityHint));
        OnPropertyChanged(nameof(CanCreate));
        OnPropertyChanged(nameof(IsComposerCentered));
    }

    partial void OnAudioOnlyChanged(bool value)
    {
        OnPropertyChanged(nameof(OptionsTitle));
        OnPropertyChanged(nameof(ShowQualityHint));
        OnPropertyChanged(nameof(CanCreate));
    }

    partial void OnAudioFormatChanged(string value) => OnPropertyChanged(nameof(CanCreate));

    /// <summary>
    /// Downloads the whole source with the default quality.
    ///
    /// The client sends one request; probing and job creation happen in the
    /// core, and the resulting job arrives as a normal event. The configuration
    /// cards disappear immediately, and an inspection started by the explicit
    /// path is cancelled so two probes never compete for the same URL.
    /// </summary>
    [RelayCommand]
    private async Task QuickDownloadAsync()
    {
        if (IsQuickStarting)
        {
            return;
        }
        var url = Url.Trim();
        if (string.IsNullOrWhiteSpace(url))
        {
            return;
        }
        IsQuickStarting = true;
        Error = string.Empty;
        Status = Localizer.Instance["add.preparing"];
        IsAdvanced = false;
        Title = string.Empty;
        AudioOnly = false;
        RemoveAds = false;
        SelectedQuality = "best";
        ResetItems();
        await CancelProbeAsync();
        try
        {
            if (string.IsNullOrEmpty(_quickRequestId))
            {
                _quickRequestId = Guid.NewGuid().ToString("N");
            }
            var response = await _host.CallAsync(
                Requests.QuickDownload(_quickRequestId, url),
                CancellationToken.None);
            Responses.EnsureSuccess(response);
            _quickRequestId = string.Empty;
            Url = string.Empty;
            Status = Localizer.Instance["add.queued"];
        }
        catch (Exception error)
        {
            Error = error.Message;
            Status = string.Empty;
        }
        finally
        {
            IsQuickStarting = false;
        }
    }

    /// <summary>
    /// Stops the inspection started by the configuration path.
    ///
    /// A finished probe has no session left to cancel; the core answers with an
    /// error and no further handling is needed.
    /// </summary>
    private async Task CancelProbeAsync()
    {
        var probeId = _probeId;
        _probeId = string.Empty;
        if (string.IsNullOrEmpty(probeId))
        {
            return;
        }
        try
        {
            await _host.CallAsync(Requests.CancelProbe(probeId), CancellationToken.None);
        }
        catch (InvalidOperationException)
        {
            // The core is not connected; the probe dies with the connection.
        }
    }

    /// <summary>Starts an explicit inspection and reveals the option cards.</summary>
    [RelayCommand]
    private async Task ConfigureAsync()
    {
        if (IsInspecting)
        {
            return;
        }
        var url = Url.Trim();
        if (string.IsNullOrWhiteSpace(url))
        {
            return;
        }
        IsAdvanced = true;
        IsInspecting = true;
        Error = string.Empty;
        Status = Localizer.Instance["add.inspecting"];
        await CancelProbeAsync();
        ResetItems();
        _requestId = Guid.NewGuid().ToString("N");
        try
        {
            var response = await _host.CallAsync(
                Requests.Probe(url, BuildOptions()),
                CancellationToken.None);
            Responses.EnsureSuccess(response);
            if (response.KindCase == Response.KindOneofCase.ProbeStarted)
            {
                _probeId = response.ProbeStarted.ProbeId;
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
        finally
        {
            IsInspecting = false;
        }
    }

    [RelayCommand]
    private async Task CreateAsync()
    {
        if (!CanCreate || string.IsNullOrEmpty(_probeId))
        {
            return;
        }
        IsCreating = true;
        Error = string.Empty;
        try
        {
            var selection = Items.Where(item => item.IsSelected).Select(item => item.Index);
            var response = await _host.CallAsync(
                Requests.CreateJob(_requestId, _probeId, selection, string.Empty, BuildOptions(), Title),
                CancellationToken.None);
            Responses.EnsureSuccess(response);
            Status = Localizer.Instance["add.queued"];
            ResetItems();
            RemoveAds = false;
            Url = string.Empty;
            Title = string.Empty;
            _probeId = string.Empty;
            _requestId = Guid.NewGuid().ToString("N");
            IsAdvanced = false;
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
        finally
        {
            IsCreating = false;
        }
    }

    [RelayCommand]
    private void SelectAll()
    {
        SetSelection(selected: true);
    }

    [RelayCommand]
    private void SelectNone()
    {
        SetSelection(selected: false);
    }

    private void SetSelection(bool selected)
    {
        _suspendQualityUpdates = true;
        try
        {
            foreach (var item in Items)
            {
                item.IsSelected = selected;
            }
        }
        finally
        {
            _suspendQualityUpdates = false;
        }
        OnPropertyChanged(nameof(CanCreate));
        RecomputeCommonHeights();
        ApplyQualityOptions();
    }

    private void ResetItems()
    {
        foreach (var item in Items)
        {
            item.PropertyChanged -= OnItemPropertyChanged;
        }
        Items.Clear();
        _commonHeights.Clear();
        _commonUnknown = false;
        _commonContributors = 0;
        ApplyQualityOptions();
        OnPropertyChanged(nameof(CanCreate));
        OnPropertyChanged(nameof(ShowItems));
        OnPropertyChanged(nameof(IsComposerCentered));
    }

    private void OnItemPropertyChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName != nameof(ProbeItemRow.IsSelected) || _suspendQualityUpdates)
        {
            return;
        }
        OnPropertyChanged(nameof(CanCreate));
        RecomputeCommonHeights();
        ApplyQualityOptions();
    }

    /// <summary>
    /// Folds one selected item into the shared height set.
    ///
    /// An item without format metadata makes the shared set unknown: no concrete
    /// height is guaranteed to work for it, so only an abstract quality remains.
    /// </summary>
    private void IncludeInCommonHeights(ProbeItemRow item)
    {
        if (_commonUnknown)
        {
            return;
        }
        if (item.VideoHeights.Count == 0)
        {
            _commonUnknown = true;
            _commonHeights.Clear();
            _commonContributors = 0;
            return;
        }
        _commonHeights = _commonContributors == 0
            ? item.VideoHeights.ToList()
            : _commonHeights.Intersect(item.VideoHeights).ToList();
        _commonContributors++;
    }

    private void RecomputeCommonHeights()
    {
        _commonHeights.Clear();
        _commonUnknown = false;
        _commonContributors = 0;
        foreach (var item in Items)
        {
            if (item.IsSelected)
            {
                IncludeInCommonHeights(item);
            }
        }
    }

    /// <summary>
    /// Publishes the shared heights to the combo box.
    ///
    /// The collection is only rewritten when the offered list changes, so a
    /// streaming playlist does not rebuild the control for every item. The
    /// current choice survives when it is still offered.
    /// </summary>
    private void ApplyQualityOptions()
    {
        var desired = QualityOptions.Contains(SelectedQuality) ? SelectedQuality : "best";
        var next = new List<string> { "best" };
        if (!_commonUnknown)
        {
            next.AddRange(_commonHeights
                .OrderByDescending(height => height)
                .Select(height => $"{height}p"));
        }
        if (!next.SequenceEqual(QualityOptions))
        {
            QualityOptions.Clear();
            foreach (var value in next)
            {
                QualityOptions.Add(value);
            }
        }
        SelectedQuality = QualityOptions.Contains(desired) ? desired : "best";
        OnPropertyChanged(nameof(ShowQualityHint));
    }

    private DownloadOptionsDto BuildOptions()
    {
        var quality = AudioOnly ? "audio" : SelectedQuality;
        return new DownloadOptionsDto
        {
            Quality = quality,
            AudioFormat = AudioFormat,
            Sponsorblock = RemoveAds ? "remove" : "disabled",
            EmbedMetadata = true,
            Retries = 3,
            ConcurrentFragments = 1,
            Aria2CEnabled = false,
            Aria2CConnections = 4,
            Aria2CSplit = 4,
            Aria2CMinSplitSizeMb = 1,
        };
    }

    /// <summary>Applies one probe event to the item list.</summary>
    public void HandleEvent(Event value)
    {
        if (value.KindCase != Event.KindOneofCase.Probe)
        {
            return;
        }

        var probe = value.Probe;
        if (string.IsNullOrEmpty(_probeId) || probe.ProbeId != _probeId)
        {
            return;
        }

        switch (probe.KindCase)
        {
            case ProbeEventDto.KindOneofCase.Item:
                var dto = probe.Item.Item;
                if (dto is not null && Items.All(item => item.Index != dto.Index))
                {
                    var row = new ProbeItemRow(dto);
                    row.PropertyChanged += OnItemPropertyChanged;
                    Items.Add(row);
                    if (row.IsSelected)
                    {
                        IncludeInCommonHeights(row);
                    }
                    ApplyQualityOptions();
                    OnPropertyChanged(nameof(CanCreate));
                    OnPropertyChanged(nameof(ShowItems));
                    OnPropertyChanged(nameof(IsComposerCentered));
                }
                Status = Localizer.Instance.Format("add.found", Items.Count);
                break;
            case ProbeEventDto.KindOneofCase.Finished:
                Title = string.IsNullOrWhiteSpace(probe.Finished.Title) ? Title : probe.Finished.Title;
                if (probe.Finished.Error is not null)
                {
                    Error = $"{probe.Finished.Error.Code}: {probe.Finished.Error.Message}";
                }
                Status = Localizer.Instance["add.probe_finished"];
                IsInspecting = false;
                OnPropertyChanged(nameof(CanCreate));
                break;
        }
    }

    public override void RefreshLocalization()
    {
        Downloads.RefreshLocalization();
        base.RefreshLocalization();
    }

    private void OnDownloadsPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(DownloadsViewModel.HasJobs))
        {
            OnPropertyChanged(nameof(IsComposerCentered));
        }
    }

    public void Dispose()
    {
        Downloads.PropertyChanged -= OnDownloadsPropertyChanged;
    }
}
