using System.Collections.ObjectModel;
using System.Text;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Diagnostics page: core information, log tail and an exportable package.
///
/// The export is a JSON document produced by the core; it never contains
/// secrets because redaction happens before logging and in the export itself.
/// </summary>
public sealed partial class DiagnosticsViewModel : ViewModelBase
{
    private readonly CoreHostService _host;

    [ObservableProperty]
    private string _coreVersion = string.Empty;

    [ObservableProperty]
    private string _os = string.Empty;

    [ObservableProperty]
    private string _dataDirectory = string.Empty;

    [ObservableProperty]
    private string _databaseSize = string.Empty;

    [ObservableProperty]
    private string _freeDisk = string.Empty;

    [ObservableProperty]
    private string _toolchainState = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private string _diagnosticsPayload = string.Empty;

    public DiagnosticsViewModel(CoreHostService host)
    {
        _host = host;
    }

    public ObservableCollection<string> LogLines { get; } = new();

    public async Task LoadAsync(CancellationToken cancellationToken)
    {
        try
        {
            var info = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Info(), cancellationToken).ConfigureAwait(false));
            if (info.KindCase == Response.KindOneofCase.SystemInfo)
            {
                var value = info.SystemInfo;
                CoreVersion = value.CoreVersion;
                Os = value.Os;
                DataDirectory = value.DataDir;
                DatabaseSize = Formatters.Bytes(value.DatabaseSizeBytes);
                FreeDisk = Formatters.Bytes(value.FreeDiskBytes);
                ToolchainState = value.ToolchainReady
                    ? Localizer.Instance["diagnostics.toolchain_healthy"]
                    : Localizer.Instance["diagnostics.toolchain_missing"];
            }

            var logs = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Logs(500), cancellationToken).ConfigureAwait(false));
            if (logs.KindCase == Response.KindOneofCase.Logs)
            {
                LogLines.Clear();
                foreach (var line in logs.Logs.Lines)
                {
                    LogLines.Add(line);
                }
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task RefreshAsync()
    {
        await LoadAsync(CancellationToken.None);
    }

    [RelayCommand]
    private async Task ExportAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Diagnostics(), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.Diagnostics)
            {
                DiagnosticsPayload = response.Diagnostics.Payload;
                var builder = new StringBuilder();
                builder.AppendLine(DiagnosticsPayload);
                builder.AppendLine();
                foreach (var line in LogLines)
                {
                    builder.AppendLine(line);
                }
                var path = Path.Combine(
                    _host.DataDirectory,
                    $"diagnostics-{DateTime.Now:yyyyMMdd-HHmmss}.txt");
                await File.WriteAllTextAsync(path, builder.ToString()).ConfigureAwait(false);
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }
}
