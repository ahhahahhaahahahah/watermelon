using System.Collections.ObjectModel;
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
/// </summary>
public sealed partial class AddViewModel : ViewModelBase
{
    private readonly CoreHostService _host;
    private string _probeId = string.Empty;
    private string _requestId = Guid.NewGuid().ToString("N");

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
    private string _formatPreset = "best";

    [ObservableProperty]
    private string _audioFormat = "mp3";

    [ObservableProperty]
    private bool _audioOnly;

    [ObservableProperty]
    private string _status = string.Empty;

    [ObservableProperty]
    private int _selectedFormatIndex;

    public AddViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<ProbeItemRow> Items { get; } = new();

    public string[] FormatPresets { get; } = { "best", "2160p", "1440p", "1080p", "720p", "480p" };

    public string[] AudioFormats { get; } = { "mp3", "m4a", "opus", "flac", "wav" };

    public bool UrlMode
    {
        get => !SearchMode;
        set => SearchMode = !value;
    }

    public bool CanCreate => Items.Any(item => item.IsSelected) && !IsCreating;

    partial void OnSearchModeChanged(bool value)
    {
        OnPropertyChanged(nameof(UrlMode));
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
        Items.Clear();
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
            Items.Clear();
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
        foreach (var item in Items)
        {
            item.IsSelected = true;
        }
        OnPropertyChanged(nameof(CanCreate));
    }

    [RelayCommand]
    private void SelectNone()
    {
        foreach (var item in Items)
        {
            item.IsSelected = false;
        }
        OnPropertyChanged(nameof(CanCreate));
    }

    private DownloadOptionsDto BuildOptions()
    {
        var preset = AudioOnly ? "audio" : FormatPreset;
        return new DownloadOptionsDto
        {
            FormatPreset = preset,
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
                    Items.Add(new ProbeItemRow(dto));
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
