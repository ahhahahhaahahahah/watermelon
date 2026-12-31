using System.ComponentModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Add page: one link, one download button, the parameters card and the
/// downloads section.
///
/// A download is one core request. The core probes the URL, creates the job and
/// fetches the previews itself, so the page never holds a probe session and
/// never sends a quality choice: the parameters card stores the defaults the
/// core applies.
///
/// The page keeps the downloads section alive while settings or parameters are
/// open, so a running transfer keeps updating behind them.
/// </summary>
public sealed partial class AddViewModel : ViewModelBase, IDisposable
{
    private readonly CoreHostService _host;
    private string _quickRequestId = string.Empty;
    private string _errorCode = string.Empty;
    private string _errorDetail = string.Empty;

    [ObservableProperty]
    private string _url = string.Empty;

    [ObservableProperty]
    private bool _isQuickStarting;

    [ObservableProperty]
    private bool _isDownloadsOpen = true;

    [ObservableProperty]
    private string _error = string.Empty;

    public AddViewModel(CoreHostService host)
    {
        _host = host;
        Downloads = new DownloadsViewModel(host);
        Downloads.PropertyChanged += OnDownloadsPropertyChanged;
        Parameters = new ParametersViewModel(host);
        Parameters.PropertyChanged += OnParametersPropertyChanged;
    }

    public DownloadsViewModel Downloads { get; }

    public ParametersViewModel Parameters { get; }

    /// <summary>True while at least one task is transferring data.</summary>
    public bool IsDownloading => Downloads.IsDownloading;

    /// <summary>True when the download list has a collapse control.</summary>
    public bool ShowDownloadsToggle => Downloads.HasTasks;

    /// <summary>True when the download list is both present and expanded.</summary>
    public bool HasDownloads => Downloads.HasTasks && IsDownloadsOpen;

    /// <summary>True while the composer is the only content on the page.</summary>
    public bool IsComposerCentered => !Parameters.IsOpen && !HasDownloads;

    /// <summary>Label of the download list toggle.</summary>
    public string DownloadsToggleLabel => IsDownloadsOpen
        ? Localizer.Instance["downloads.hide"]
        : Localizer.Instance["downloads.show"];

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        await Downloads.LoadAsync(cancellationToken);
        await Parameters.LoadAsync(cancellationToken);
        NotifyLayout();
    }

    partial void OnIsDownloadsOpenChanged(bool value) => NotifyLayout();

    /// <summary>
    /// Clears the idempotency key when the user edits the link.
    ///
    /// The key identifies one source. Reusing it for a different link would
    /// return the previous job instead of starting the new download.
    /// </summary>
    partial void OnUrlChanged(string value) => _quickRequestId = string.Empty;

    /// <summary>
    /// Downloads the whole source with the stored parameters.
    ///
    /// The client sends one request; probing, job creation and previews happen
    /// in the core, and the resulting cards arrive as normal events.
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
        ClearError();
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
            // The job is admitted before its source is resolved, so the field is
            // cleared at once; the queue row already carries the link.
            Url = string.Empty;
        }
        catch (Exception error)
        {
            SetError(error);
        }
        finally
        {
            IsQuickStarting = false;
        }
    }

    /// <summary>Runs the download from the Enter key in the link field.</summary>
    [RelayCommand]
    private Task SubmitAsync()
    {
        return QuickDownloadAsync();
    }

    [RelayCommand]
    private void ToggleDownloads()
    {
        IsDownloadsOpen = !IsDownloadsOpen;
    }

    public override void RefreshLocalization()
    {
        Downloads.RefreshLocalization();
        Parameters.RefreshLocalization();
        if (_errorCode.Length > 0)
        {
            Error = ErrorMessage.ForCode(_errorCode, _errorDetail);
        }
        NotifyLayout();
        base.RefreshLocalization();
    }

    private void OnDownloadsPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(DownloadsViewModel.HasTasks)
            or nameof(DownloadsViewModel.IsDownloading))
        {
            NotifyLayout();
            OnPropertyChanged(nameof(IsDownloading));
        }
    }

    private void OnParametersPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(ParametersViewModel.IsOpen))
        {
            NotifyLayout();
        }
    }

    /// <summary>
    /// Raises every property the composer layout depends on.
    ///
    /// The toggle label belongs to the layout: collapsing or expanding the list
    /// must switch the button between "Show downloads" and "Hide downloads" in
    /// the same pass that hides the rows.
    /// </summary>
    private void NotifyLayout()
    {
        OnPropertyChanged(nameof(HasDownloads));
        OnPropertyChanged(nameof(ShowDownloadsToggle));
        OnPropertyChanged(nameof(DownloadsToggleLabel));
        OnPropertyChanged(nameof(IsComposerCentered));
    }

    private void SetError(Exception error)
    {
        Error = ErrorMessage.Describe(error);
        _errorCode = string.Empty;
        _errorDetail = string.Empty;
    }

    private void ClearError()
    {
        _errorCode = string.Empty;
        _errorDetail = string.Empty;
        Error = string.Empty;
    }

    public void Dispose()
    {
        Downloads.PropertyChanged -= OnDownloadsPropertyChanged;
        Parameters.PropertyChanged -= OnParametersPropertyChanged;
        Downloads.Dispose();
        Parameters.Dispose();
    }
}
