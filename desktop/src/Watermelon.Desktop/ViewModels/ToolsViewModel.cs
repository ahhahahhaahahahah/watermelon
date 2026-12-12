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
/// Tools page: install, verify, activate and remove toolchain sets.
///
/// Installation progress streams as events; the page never polls.
/// </summary>
public sealed partial class ToolsViewModel : ViewModelBase
{
    private readonly CoreHostService _host;

    [ObservableProperty]
    private ToolchainRow? _selected;

    [ObservableProperty]
    private string _activeSetId = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private string _installStage = string.Empty;

    [ObservableProperty]
    private double _installProgress;

    [ObservableProperty]
    private bool _isInstalling;

    public ToolsViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<ToolchainRow> Sets { get; } = new();

    public string EmptyLabel => Localizer.Instance["tools.none"];

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Tools(), cancellationToken).ConfigureAwait(false));
            Apply(response);
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task InstallAsync()
    {
        IsInstalling = true;
        InstallProgress = 0;
        Error = string.Empty;
        try
        {
            var response = await _host.CallAsync(
                Requests.InstallTools(string.Empty),
                CancellationToken.None);
            Responses.EnsureSuccess(response);
            InstallStage = Localizer.Instance["tools.installing"];
        }
        catch (Exception error)
        {
            Error = error.Message;
            IsInstalling = false;
        }
    }

    [RelayCommand]
    private async Task CheckAsync(ToolchainRow? row)
    {
        if (row is null)
        {
            return;
        }
        await RunAsync(Requests.CheckTools(row.SetId));
    }

    [RelayCommand]
    private async Task ActivateAsync(ToolchainRow? row)
    {
        if (row is null)
        {
            return;
        }
        await RunAsync(Requests.ActivateTools(row.SetId));
    }

    [RelayCommand]
    private async Task RemoveAsync(ToolchainRow? row)
    {
        if (row is null)
        {
            return;
        }
        await RunAsync(Requests.RemoveTools(row.SetId));
    }

    private async Task RunAsync(Request request)
    {
        Error = string.Empty;
        try
        {
            var response = await _host.CallAsync(request, CancellationToken.None);
            Responses.EnsureSuccess(response);
            Apply(response);
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    private void Apply(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.Tools)
        {
            return;
        }
        ActiveSetId = response.Tools.ActiveSetId;
        Sets.Clear();
        foreach (var set in response.Tools.Sets)
        {
            Sets.Add(new ToolchainRow(set));
        }
    }

    public void HandleEvent(Event value)
    {
        switch (value.KindCase)
        {
            case Event.KindOneofCase.ToolchainInstallProgress:
                var progress = value.ToolchainInstallProgress;
                InstallStage = string.IsNullOrEmpty(progress.Component)
                    ? progress.Stage
                    : $"{progress.Stage}: {progress.Component}";
                if (progress.HasTotal && progress.Total > 0)
                {
                    InstallProgress = Math.Clamp(progress.Downloaded * 100.0 / progress.Total, 0, 100);
                }
                if (!string.IsNullOrEmpty(progress.Error))
                {
                    Error = progress.Error;
                    IsInstalling = false;
                }
                if (progress.Stage is "completed" or "failed")
                {
                    IsInstalling = false;
                }
                break;
            case Event.KindOneofCase.ToolchainChanged:
                var toolchain = value.ToolchainChanged.Toolchain;
                if (toolchain is not null)
                {
                    ActiveSetId = toolchain.SetId;
                    var row = Sets.FirstOrDefault(set => set.SetId == toolchain.SetId);
                    if (row is null)
                    {
                        Sets.Insert(0, new ToolchainRow(toolchain));
                    }
                    else
                    {
                        row.Update(toolchain);
                    }
                }
                _ = LoadAsync(CancellationToken.None);
                break;
        }
    }
}
