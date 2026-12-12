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
/// Queue page: jobs with live progress, task drill-down and commands.
///
/// Progress events update wrappers in place, so a hundred ticks per second do
/// not rebuild the list.
/// </summary>
public sealed partial class QueueViewModel : ViewModelBase
{
    private readonly CoreHostService _host;

    [ObservableProperty]
    private JobRow? _selectedJob;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private bool _isLoading;

    public QueueViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<JobRow> Jobs { get; } = new();

    public ObservableCollection<TaskRow> Tasks { get; } = new();

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        IsLoading = true;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Jobs(200), cancellationToken).ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.Jobs)
            {
                Jobs.Clear();
                foreach (var job in response.Jobs.Jobs)
                {
                    Jobs.Add(new JobRow(job));
                }
            }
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

    partial void OnSelectedJobChanged(JobRow? value)
    {
        Tasks.Clear();
        if (value is not null)
        {
            _ = LoadTasksAsync(value);
        }
    }

    private async Task LoadTasksAsync(JobRow job)
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Tasks(job.Id, 0, 500), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.Tasks)
            {
                Tasks.Clear();
                foreach (var task in response.Tasks.Tasks)
                {
                    Tasks.Add(new TaskRow(task));
                }
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task PauseAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        await RunAsync(Requests.PauseJob(job.Id));
    }

    [RelayCommand]
    private async Task ResumeAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        await RunAsync(Requests.ResumeJob(job.Id));
    }

    [RelayCommand]
    private async Task CancelAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        await RunAsync(Requests.CancelJob(job.Id));
    }

    [RelayCommand]
    private async Task RemoveAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        await RunAsync(Requests.RemoveJob(job.Id));
        Jobs.Remove(job);
        if (SelectedJob == job)
        {
            SelectedJob = null;
        }
    }

    [RelayCommand]
    private async Task RetryFailedAsync(JobRow? job)
    {
        if (job is null)
        {
            return;
        }
        await RunAsync(Requests.RetryFailed(job.Id));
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
                var dto = value.JobChanged.Job;
                var row = Jobs.FirstOrDefault(job => job.Id == dto.Id);
                if (row is null)
                {
                    Jobs.Insert(0, new JobRow(dto));
                }
                else
                {
                    row.Update(dto);
                }
                break;
            case Event.KindOneofCase.JobProgress:
                var progress = value.JobProgress;
                var jobRow = Jobs.FirstOrDefault(job => job.Id == progress.JobId);
                jobRow?.UpdateProgress(progress);
                break;
            case Event.KindOneofCase.TaskChanged:
                var taskDto = value.TaskChanged.Task;
                if (SelectedJob is not null && taskDto.JobId == SelectedJob.Id)
                {
                    var taskRow = Tasks.FirstOrDefault(task => task.Id == taskDto.Id);
                    if (taskRow is null)
                    {
                        Tasks.Add(new TaskRow(taskDto));
                    }
                    else
                    {
                        taskRow.Update(taskDto);
                    }
                }
                break;
            case Event.KindOneofCase.TaskProgress:
                var taskProgress = value.TaskProgress;
                if (SelectedJob is not null && taskProgress.JobId == SelectedJob.Id)
                {
                    Tasks.FirstOrDefault(task => task.Id == taskProgress.TaskId)
                        ?.UpdateProgress(taskProgress);
                }
                break;
        }
    }

    public string EmptyLabel => Localizer.Instance["queue.empty"];
}
