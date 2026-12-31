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
/// The section renders one card per task, so a playlist shows every item and
/// every card owns its own pause, resume, folder and remove actions. Cards are
/// reconciled by id, so a progress tick updates a card in place instead of
/// rebuilding the list. A card is hidden until its preview attempt finished;
/// the core sends the change that makes it visible.
/// </summary>
public sealed partial class DownloadsViewModel : ViewModelBase, IDisposable
{
    private readonly CoreHostService _host;
    /// <summary>
    /// Finished files of the current session, keyed by task id.
    ///
    /// A task change carries no library data. Without this map a progress tick
    /// would replace a card that already knows its file with a copy that does
    /// not, and the open and reveal actions would disappear.
    /// </summary>
    private readonly Dictionary<string, (string EntryId, string Path)> _library = new(StringComparer.Ordinal);
    private bool _loadInFlight;
    private bool _loadAgain;

    [ObservableProperty]
    private string _error = string.Empty;

    public DownloadsViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<TaskRow> Tasks { get; } = new();

    /// <summary>Admitted jobs that do not have task cards yet.</summary>
    public ObservableCollection<JobRow> PendingJobs { get; } = new();

    public bool HasTasks => Tasks.Count > 0 || PendingJobs.Count > 0;

    /// <summary>
    /// Applies the task list carried by a snapshot.
    ///
    /// A reconnect requests a fresh snapshot, but the core only pushes events
    /// for changes. Without this step the cards would keep the state from before
    /// the connection was lost.
    /// </summary>
    public void ApplySnapshot(IEnumerable<JobDto> jobs, IEnumerable<TaskDto> tasks)
    {
        var taskList = tasks.ToList();
        Reconcile(taskList);
        ReconcilePendingJobs(jobs, taskList);
        NotifyTasksChanged();
    }

    /// <summary>True while at least one task is transferring data.</summary>
    public bool IsDownloading => Tasks.Any(task => task.State is "running" or "finalizing");

    /// <summary>
    /// Loads the newest task cards.
    ///
    /// A snapshot or a reconnect can request a reload while another one is in
    /// flight. The second request marks the current load dirty instead of
    /// starting a parallel request; the loop repeats once and applies only the
    /// newest answer on the UI thread.
    /// </summary>
    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        if (_loadInFlight)
        {
            _loadAgain = true;
            return;
        }
        _loadInFlight = true;
        try
        {
            do
            {
                _loadAgain = false;
                try
                {
                    var response = Responses.EnsureSuccess(
                        await _host.CallAsync(Requests.RecentTasks(300), cancellationToken));
                    if (response.KindCase == Response.KindOneofCase.Tasks)
                    {
                        Reconcile(response.Tasks.Tasks);
                    }
                }
                catch (OperationCanceledException) when (cancellationToken.IsCancellationRequested)
                {
                    return;
                }
                catch (Exception error)
                {
                    Error = ErrorMessage.Describe(error);
                }
            } while (_loadAgain && !cancellationToken.IsCancellationRequested);
        }
        finally
        {
            _loadInFlight = false;
        }
    }

    /// <summary>
    /// Reconciles the cards with a stored task set.
    ///
    /// Existing cards keep their visual tree and their loaded preview; the order
    /// follows the core, which lists the newest job first and its items in
    /// playlist order.
    /// </summary>
    private void Reconcile(IEnumerable<TaskDto> tasks)
    {
        var byId = Tasks.ToDictionary(task => task.Id, StringComparer.Ordinal);
        var ordered = new List<TaskRow>();
        foreach (var dto in tasks)
        {
            if (byId.TryGetValue(dto.Id, out var row))
            {
                row.Update(dto);
                byId.Remove(dto.Id);
            }
            else
            {
                row = new TaskRow(dto);
            }
            ordered.Add(row);
        }
        foreach (var removed in byId.Values)
        {
            removed.Dispose();
        }
        Tasks.Clear();
        foreach (var row in ordered)
        {
            Tasks.Add(row);
        }
        var seen = ordered.Select(task => task.Id).ToHashSet(StringComparer.Ordinal);
        foreach (var id in _library.Keys.Where(id => !seen.Contains(id)).ToList())
        {
            _library.Remove(id);
        }
        NotifyTasksChanged();
    }

    [RelayCommand]
    private Task PauseAsync(TaskRow? task)
    {
        return task is null ? Task.CompletedTask : RunAsync(Requests.PauseTask(task.Id));
    }

    [RelayCommand]
    private Task ResumeAsync(TaskRow? task)
    {
        return task is null ? Task.CompletedTask : RunAsync(Requests.ResumeTask(task.Id));
    }

    /// <summary>Opens the finished file of one card.</summary>
    [RelayCommand]
    private Task OpenAsync(TaskRow? task)
    {
        return task is null || !task.CanOpen
            ? Task.CompletedTask
            : RunAsync(Requests.OpenLibraryEntry(task.LibraryEntryId));
    }

    /// <summary>Reveals the finished file of one card in the file manager.</summary>
    [RelayCommand]
    private Task RevealAsync(TaskRow? task)
    {
        return task is null || !task.CanReveal
            ? Task.CompletedTask
            : RunAsync(Requests.RevealLibraryEntry(task.LibraryEntryId));
    }

    /// <summary>
    /// Removes one card.
    ///
    /// An active task is cancelled: the core stops its runner, discards staging
    /// and drops the preview. A finished task only loses its card; the
    /// downloaded file and its library record stay. The card disappears
    /// immediately and a failure reloads the list so the UI never keeps a card
    /// the core still owns.
    /// </summary>
    [RelayCommand]
    private async Task RemoveAsync(TaskRow? task)
    {
        if (task is null)
        {
            return;
        }
        Error = string.Empty;
        Tasks.Remove(task);
        _library.Remove(task.Id);
        task.Dispose();
        NotifyTasksChanged();
        try
        {
            Responses.EnsureSuccess(
                await _host.CallAsync(Requests.RemoveTask(task.Id), CancellationToken.None));
        }
        catch (Exception error)
        {
            Error = ErrorMessage.Describe(error);
            await LoadAsync(CancellationToken.None);
        }
    }

    /// <summary>
    /// Removes an admitted job that has not produced task cards yet.
    ///
    /// The core cancels the active source resolution and deletes the job, so a
    /// late probe result cannot recreate the row.
    /// </summary>
    [RelayCommand]
    private async Task RemovePendingJobAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        Error = string.Empty;
        PendingJobs.Remove(job);
        NotifyTasksChanged();
        try
        {
            Responses.EnsureSuccess(
                await _host.CallAsync(Requests.RemoveJob(job.Id), CancellationToken.None));
        }
        catch (Exception error)
        {
            Error = ErrorMessage.Describe(error);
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
            Error = ErrorMessage.Describe(error);
        }
    }

    public void HandleEvent(Event value)
    {
        switch (value.KindCase)
        {
            case Event.KindOneofCase.JobChanged:
                ApplyJob(value.JobChanged.Job);
                break;
            case Event.KindOneofCase.TaskChanged:
                ApplyTask(value.TaskChanged.Task);
                break;
            case Event.KindOneofCase.TaskProgress:
                ApplyProgress(value.TaskProgress);
                break;
            case Event.KindOneofCase.TaskRemoved:
                RemoveRow(value.TaskRemoved.TaskId);
                break;
            case Event.KindOneofCase.JobRemoved:
                RemoveJob(value.JobRemoved.JobId);
                break;
            case Event.KindOneofCase.LibraryChanged:
                _ = ApplyLibraryAsync(value.LibraryChanged.Entry);
                break;
        }
    }

    /// <summary>
    /// Applies one task.
    ///
    /// A new card joins the cards of its job, so items of one playlist stay
    /// together and a new job appears above the older ones.
    /// </summary>
    private void ApplyTask(TaskDto? dto)
    {
        if (dto is null)
        {
            return;
        }
        var row = Tasks.FirstOrDefault(task => task.Id == dto.Id);
        if (row is not null)
        {
            row.Update(dto);
        }
        else
        {
            row = new TaskRow(dto);
            RemovePendingJobFor(dto.JobId);
            var first = Tasks.FirstOrDefault(task => task.JobId == dto.JobId);
            if (first is null)
            {
                Tasks.Insert(0, row);
            }
            else
            {
                var later = Tasks.FirstOrDefault(task =>
                    task.JobId == dto.JobId && task.Index > row.Index);
                var insertAt = later is not null
                    ? Tasks.IndexOf(later)
                    : Tasks.IndexOf(Tasks.Last(task => task.JobId == dto.JobId)) + 1;
                Tasks.Insert(insertAt, row);
            }
        }
        RestoreLibrary(row);
        NotifyTasksChanged();
    }

    /// <summary>
    /// Applies one job state to the pending-job list.
    ///
    /// An admitted job is visible while it resolves its source and while its
    /// manifest is being materialized. As soon as the first task arrives the
    /// task card takes over, so the same item is never shown twice.
    /// </summary>
    private void ApplyJob(JobDto? dto)
    {
        if (dto is null)
        {
            return;
        }
        if (Tasks.Any(task => task.JobId == dto.Id))
        {
            RemovePendingJobFor(dto.Id);
            NotifyTasksChanged();
            return;
        }
        if (dto.State is "probing" or "queued" or "failed")
        {
            UpsertPendingJob(dto);
        }
        else
        {
            RemovePendingJobFor(dto.Id);
        }
        NotifyTasksChanged();
    }

    private void UpsertPendingJob(JobDto dto)
    {
        var row = PendingJobs.FirstOrDefault(job => job.Id == dto.Id);
        if (row is not null)
        {
            row.Update(dto);
            return;
        }
        PendingJobs.Insert(0, new JobRow(dto));
    }

    private void ReconcilePendingJobs(IEnumerable<JobDto> jobs, IEnumerable<TaskDto> tasks)
    {
        var withTasks = tasks.Select(task => task.JobId).ToHashSet(StringComparer.Ordinal);
        var byId = PendingJobs.ToDictionary(job => job.Id, StringComparer.Ordinal);
        var ordered = new List<JobRow>();
        foreach (var dto in jobs)
        {
            if (withTasks.Contains(dto.Id) || dto.State is not ("probing" or "queued" or "failed"))
            {
                continue;
            }
            if (byId.TryGetValue(dto.Id, out var row))
            {
                row.Update(dto);
                byId.Remove(dto.Id);
            }
            else
            {
                row = new JobRow(dto);
            }
            ordered.Add(row);
        }
        PendingJobs.Clear();
        foreach (var row in ordered)
        {
            PendingJobs.Add(row);
        }
    }

    private void RemovePendingJobFor(string jobId)
    {
        var row = PendingJobs.FirstOrDefault(job => job.Id == jobId);
        if (row is not null)
        {
            PendingJobs.Remove(row);
        }
    }

    /// <summary>Puts back the file data a task change does not carry.</summary>
    private void RestoreLibrary(TaskRow row)
    {
        if (!string.IsNullOrEmpty(row.LibraryEntryId))
        {
            return;
        }
        if (_library.TryGetValue(row.Id, out var entry))
        {
            row.SetLibrary(entry.EntryId, entry.Path);
        }
    }

    private void ApplyProgress(TaskProgressDto? progress)
    {
        if (progress is null)
        {
            return;
        }
        Tasks.FirstOrDefault(task => task.Id == progress.TaskId)?.UpdateProgress(progress);
        OnPropertyChanged(nameof(IsDownloading));
    }

    /// <summary>
    /// Records the finished file on its card.
    ///
    /// The change event carries the library entry without an absolute path,
    /// because the event bus has no output roots. The card asks for the entry
    /// once, which returns the resolved path the open, reveal and drag actions
    /// need. A failed request leaves the card without file actions instead of
    /// pointing at a path that does not exist.
    /// </summary>
    private async Task ApplyLibraryAsync(LibraryEntryDto? entry)
    {
        if (entry is null)
        {
            return;
        }
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                    Requests.GetLibraryEntry(entry.Id),
                    CancellationToken.None));
            if (response.KindCase != Response.KindOneofCase.LibraryEntry)
            {
                return;
            }
            var dto = response.LibraryEntry;
            var primary = dto.Artifacts
                .FirstOrDefault(artifact => artifact.Kind is "video" or "audio")
                ?? dto.Artifacts.FirstOrDefault();
            var path = primary?.AbsolutePath ?? string.Empty;
            var row = Tasks.FirstOrDefault(task => task.Id == dto.TaskId);
            if (row is null)
            {
                return;
            }
            _library[dto.TaskId] = (dto.Id, path);
            row.SetLibrary(dto.Id, path);
            NotifyTasksChanged();
        }
        catch (Exception error)
        {
            Error = ErrorMessage.Describe(error);
        }
    }

    private void RemoveRow(string id)
    {
        var row = Tasks.FirstOrDefault(task => task.Id == id);
        if (row is null)
        {
            return;
        }
        Tasks.Remove(row);
        _library.Remove(id);
        row.Dispose();
        NotifyTasksChanged();
    }

    private void RemoveJob(string jobId)
    {
        RemovePendingJobFor(jobId);
        for (var index = Tasks.Count - 1; index >= 0; index--)
        {
            if (Tasks[index].JobId != jobId)
            {
                continue;
            }
            var row = Tasks[index];
            _library.Remove(row.Id);
            Tasks.RemoveAt(index);
            row.Dispose();
        }
        NotifyTasksChanged();
    }

    /// <summary>
    /// Raises the aggregate flags the add page renders.
    ///
    /// A card changes its state without changing the list, so both flags are
    /// raised on every reconciliation and every card update.
    /// </summary>
    private void NotifyTasksChanged()
    {
        OnPropertyChanged(nameof(HasTasks));
        OnPropertyChanged(nameof(IsDownloading));
    }

    public override void RefreshLocalization()
    {
        foreach (var job in PendingJobs)
        {
            job.RefreshLocalization();
        }
        foreach (var task in Tasks)
        {
            task.RefreshLocalization();
        }
        base.RefreshLocalization();
    }

    public void Dispose()
    {
        PendingJobs.Clear();
        foreach (var task in Tasks)
        {
            task.Dispose();
        }
        Tasks.Clear();
        _library.Clear();
    }
}
