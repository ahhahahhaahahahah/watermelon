using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Models;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Downloads section of the add page.
///
/// A row carries everything the section renders: the scheduler already pushes
/// an aggregate with speed and remaining time, so the section never queries
/// task detail. Rows are reconciled by id, so a progress tick updates a row in
/// place instead of rebuilding the list.
/// </summary>
public sealed partial class DownloadsViewModel : ViewModelBase
{
    private readonly CoreHostService _host;
    private int _loadVersion;

    [ObservableProperty]
    private string _error = string.Empty;

    public DownloadsViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<JobRow> Jobs { get; } = new();

    public bool HasJobs => Jobs.Count > 0;

    /// <summary>True while at least one job is transferring data.</summary>
    public bool IsDownloading => Jobs.Any(job => job.State == "running");

    /// <summary>
    /// Loads the job list.
    ///
    /// A snapshot can arrive while an earlier load is still running, so only the
    /// newest answer is applied. The continuation stays on the caller's context:
    /// the collection is bound to the UI and must be mutated from it.
    /// </summary>
    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        var version = ++_loadVersion;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Jobs(200), cancellationToken));
            if (version != _loadVersion)
            {
                return;
            }
            if (response.KindCase == Response.KindOneofCase.Jobs)
            {
                Reconcile(response.Jobs.Jobs);
            }
        }
        catch (Exception error)
        {
            if (version == _loadVersion)
            {
                Error = error.Message;
            }
        }
    }

    /// <summary>
    /// Reconciles the list with a stored job set.
    ///
    /// Existing rows keep their position and their visual tree; missing rows are
    /// appended and rows the core no longer knows are removed.
    /// </summary>
    private void Reconcile(IEnumerable<JobDto> jobs)
    {
        var seen = new HashSet<string>();
        foreach (var dto in jobs)
        {
            seen.Add(dto.Id);
            var row = Jobs.FirstOrDefault(item => item.Id == dto.Id);
            if (row is null)
            {
                Jobs.Add(new JobRow(dto));
            }
            else
            {
                row.Update(dto);
            }
        }
        for (var index = Jobs.Count - 1; index >= 0; index--)
        {
            if (!seen.Contains(Jobs[index].Id))
            {
                Jobs.RemoveAt(index);
            }
        }
        NotifyJobsChanged();
    }

    [RelayCommand]
    private Task PauseAsync(JobRow? job)
    {
        return job is null ? Task.CompletedTask : RunAsync(Requests.PauseJob(job.Id));
    }

    [RelayCommand]
    private Task ResumeAsync(JobRow? job)
    {
        return job is null ? Task.CompletedTask : RunAsync(Requests.ResumeJob(job.Id));
    }

    /// <summary>
    /// Removes a job.
    ///
    /// An active job is cancelled: the core stops its runner, discards staging
    /// and answers once the partial files are gone. A finished job only loses
    /// its row; the downloaded file and its library record stay. The row
    /// disappears immediately and a failure reloads the list so the UI never
    /// keeps a row the core still owns.
    /// </summary>
    [RelayCommand]
    private async Task RemoveAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        Error = string.Empty;
        Jobs.Remove(job);
        NotifyJobsChanged();
        try
        {
            Responses.EnsureSuccess(
                await _host.CallAsync(Requests.RemoveJob(job.Id), CancellationToken.None));
        }
        catch (Exception error)
        {
            Error = error.Message;
            await LoadAsync(CancellationToken.None);
        }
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

    public void HandleEvent(Event value)
    {
        switch (value.KindCase)
        {
            case Event.KindOneofCase.JobChanged:
                ApplyJob(value.JobChanged.Job);
                break;
            case Event.KindOneofCase.JobProgress:
                ApplyProgress(value.JobProgress);
                break;
            case Event.KindOneofCase.JobRemoved:
                RemoveRow(value.JobRemoved.JobId);
                break;
        }
    }

    private void ApplyJob(JobDto? dto)
    {
        if (dto is null)
        {
            return;
        }
        var row = Jobs.FirstOrDefault(job => job.Id == dto.Id);
        if (row is null)
        {
            Jobs.Insert(0, new JobRow(dto));
        }
        else
        {
            row.Update(dto);
        }
        NotifyJobsChanged();
    }

    private void ApplyProgress(JobProgressDto? progress)
    {
        if (progress is null)
        {
            return;
        }
        Jobs.FirstOrDefault(job => job.Id == progress.JobId)?.UpdateProgress(progress);
    }

    private void RemoveRow(string id)
    {
        var row = Jobs.FirstOrDefault(job => job.Id == id);
        if (row is null)
        {
            return;
        }
        Jobs.Remove(row);
        NotifyJobsChanged();
    }

    /// <summary>
    /// Raises the aggregate flags the add page renders.
    ///
    /// A row changes its state without changing the list, so both flags are
    /// raised on every reconciliation and every job update.
    /// </summary>
    private void NotifyJobsChanged()
    {
        OnPropertyChanged(nameof(HasJobs));
        OnPropertyChanged(nameof(IsDownloading));
    }

    public override void RefreshLocalization()
    {
        foreach (var job in Jobs)
        {
            job.RefreshLocalization();
        }
        base.RefreshLocalization();
    }
}
