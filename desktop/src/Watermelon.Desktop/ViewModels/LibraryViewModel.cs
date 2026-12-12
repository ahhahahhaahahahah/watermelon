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
/// Library page: search, open, reveal and remove downloaded entries.
///
/// Removing an entry and deleting its files are separate actions; file removal
/// always goes through the recycle bin.
/// </summary>
public sealed partial class LibraryViewModel : ViewModelBase
{
    private readonly CoreHostService _host;

    [ObservableProperty]
    private string _query = string.Empty;

    [ObservableProperty]
    private LibraryRow? _selected;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private bool _isLoading;

    public LibraryViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<LibraryRow> Entries { get; } = new();

    public string EmptyLabel => Localizer.Instance["library.empty"];

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        IsLoading = true;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.LibraryRecent(200), cancellationToken)
                    .ConfigureAwait(false));
            Apply(response);
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
        finally
        {
            IsLoading = false;
        }
    }

    [RelayCommand]
    private async Task SearchAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                    Requests.LibrarySearch(Query.Trim(), 0, 200),
                    CancellationToken.None).ConfigureAwait(false));
            Apply(response);
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task OpenAsync(LibraryRow? entry)
    {
        if (entry is null)
        {
            return;
        }
        await RunAsync(Requests.LibraryOpen(entry.Id));
    }

    [RelayCommand]
    private async Task RevealAsync(LibraryRow? entry)
    {
        if (entry is null)
        {
            return;
        }
        await RunAsync(Requests.LibraryReveal(entry.Id));
    }

    [RelayCommand]
    private async Task DeleteAsync(LibraryRow? entry)
    {
        if (entry is null)
        {
            return;
        }
        await RunAsync(Requests.LibraryDelete(entry.Id, deleteFiles: false));
        Entries.Remove(entry);
    }

    [RelayCommand]
    private async Task DeleteWithFilesAsync(LibraryRow? entry)
    {
        if (entry is null)
        {
            return;
        }
        await RunAsync(Requests.LibraryDelete(entry.Id, deleteFiles: true));
        Entries.Remove(entry);
    }

    private async Task RunAsync(Request request)
    {
        try
        {
            var response = await _host.CallAsync(request, CancellationToken.None);
            Responses.EnsureSuccess(response);
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    private void Apply(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.Library)
        {
            return;
        }
        Entries.Clear();
        foreach (var entry in response.Library.Entries)
        {
            Entries.Add(new LibraryRow(entry));
        }
    }

    public void HandleEvent(Event value)
    {
        if (value.KindCase != Event.KindOneofCase.LibraryChanged)
        {
            return;
        }
        var entry = value.LibraryChanged.Entry;
        if (entry is null)
        {
            return;
        }
        Entries.Insert(0, new LibraryRow(entry));
        while (Entries.Count > 500)
        {
            Entries.RemoveAt(Entries.Count - 1);
        }
    }
}
