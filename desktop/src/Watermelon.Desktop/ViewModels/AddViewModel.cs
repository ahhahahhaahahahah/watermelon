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
/// Add page: inspect a URL or a search query, choose items and quality, create
/// a job.
///
/// Probing is asynchronous and streams results as events. The page keeps the
/// probe id and never resends the manifest.
///
/// The quality list is derived from the selected items. A height is offered
/// only when every selected item reports it, so one choice can never be
/// unavailable for an item of a mixed selection. The shared set is maintained
/// incrementally while a probe streams: a large playlist must not rescan every
/// row for every arriving item. A flat playlist entry or a search result
/// carries no format metadata, so those offer the abstract <c>best</c> choice.
/// </summary>
public sealed partial class AddViewModel : ViewModelBase
{
    private readonly CoreHostService _host;
    private string _probeId = string.Empty;
    private string _requestId = Guid.NewGuid().ToString("N");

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
    private bool _searchMode;

    [ObservableProperty]
    private string _searchQuery = string.Empty;

    [ObservableProperty]
    private uint _searchLimit = 10;

    [ObservableProperty]
    private bool _isInspecting;

    [ObservableProperty]
    private bool _isCreating;

    [ObservableProperty]
    private string _title = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private string _selectedQuality = "best";

    [ObservableProperty]
    private string _audioFormat = "mp3";

    [ObservableProperty]
    private bool _audioOnly;

    [ObservableProperty]
    private string _status = string.Empty;

    public AddViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<ProbeItemRow> Items { get; } = new();

    /// <summary>Qualities offered for the current selection, best first.</summary>
    public ObservableCollection<string> QualityOptions { get; } = new() { "best" };

    public string[] AudioFormats { get; } = { "mp3", "m4a", "opus", "flac", "wav" };

    public bool UrlMode
    {
        get => !SearchMode;
        set => SearchMode = !value;
    }

    public bool CanCreate => Items.Any(item => item.IsSelected) && !IsCreating;

    /// <summary>True when the selection exposes no concrete heights.</summary>
    public bool ShowQualityHint => QualityOptions.Count <= 1 && !AudioOnly;

    partial void OnSearchModeChanged(bool value)
    {
        OnPropertyChanged(nameof(UrlMode));
    }

    partial void OnAudioOnlyChanged(bool value)
    {
        OnPropertyChanged(nameof(ShowQualityHint));
    }

    [RelayCommand]
    private async Task InspectAsync()
    {
        if (IsInspecting)
        {
            return;
        }
        var query = SearchMode ? SearchQuery.Trim() : Url.Trim();
        if (string.IsNullOrWhiteSpace(query))
        {
            return;
        }
        IsInspecting = true;
        Error = string.Empty;
        Status = Localizer.Instance["add.inspecting"];
        ResetItems();
        _probeId = string.Empty;
        _requestId = Guid.NewGuid().ToString("N");

        try
        {
            var options = BuildOptions();
            var request = SearchMode
                ? Requests.Search(query, Math.Clamp(SearchLimit, 1u, 200u), options)
                : Requests.Probe(query, options);
            var response = await _host.CallAsync(request, CancellationToken.None);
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
                Requests.CreateJob(
                    _requestId,
                    _probeId,
                    selection,
                    string.Empty,
                    BuildOptions(),
                    Title),
                CancellationToken.None);
            Responses.EnsureSuccess(response);
            Status = Localizer.Instance["add.created"];
            ResetItems();
            Url = string.Empty;
            SearchQuery = string.Empty;
            Title = string.Empty;
            _probeId = string.Empty;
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
            EmbedMetadata = true,
            Retries = 3,
            ConcurrentFragments = 1,
            Aria2CEnabled = false,
            Aria2CConnections = 4,
            Aria2CSplit = 4,
            Aria2CMinSplitSizeMb = 1,
        };
    }

    public void HandleEvent(Event value)
    {
        if (value.KindCase != Event.KindOneofCase.Probe)
        {
            return;
        }
        var probe = value.Probe;
        if (!string.IsNullOrEmpty(_probeId) && probe.ProbeId != _probeId)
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
                }
                Status = $"{Items.Count} / {(probe.Item.HasTotalHint ? probe.Item.TotalHint : 0)}";
                break;
            case ProbeEventDto.KindOneofCase.Finished:
                Title = string.IsNullOrWhiteSpace(probe.Finished.Title) ? Title : probe.Finished.Title;
                if (probe.Finished.Error is not null)
                {
                    Error = $"{probe.Finished.Error.Code}: {probe.Finished.Error.Message}";
                }
                Status = probe.Finished.Truncated
                    ? $"{Items.Count} / {probe.Finished.Total} (truncated)"
                    : $"{Items.Count} / {probe.Finished.Total}";
                IsInspecting = false;
                OnPropertyChanged(nameof(CanCreate));
                break;
        }
    }
}
