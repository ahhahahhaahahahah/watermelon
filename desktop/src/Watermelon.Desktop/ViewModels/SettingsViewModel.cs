using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Settings page: typed limits, appearance, language, folders and updates.
///
/// Validation happens in the core; the page shows the returned error code and
/// keeps the previous settings untouched.
/// </summary>
public sealed partial class SettingsViewModel : ViewModelBase
{
    private readonly CoreHostService _host;
    private readonly ThemeService _themeService;

    [ObservableProperty]
    private uint _maxConcurrentTasks = 3;

    [ObservableProperty]
    private uint _maxPerHost = 2;

    [ObservableProperty]
    private uint _materializeWindow = 200;

    [ObservableProperty]
    private uint _probeMaxItems = 20000;

    [ObservableProperty]
    private bool _notificationsEnabled = true;

    [ObservableProperty]
    private bool _minimizeToTray = true;

    [ObservableProperty]
    private bool _autostart;

    [ObservableProperty]
    private bool _checkUpdates = true;

    [ObservableProperty]
    private string _theme = "system";

    [ObservableProperty]
    private string _language = "system";

    [ObservableProperty]
    private string _toolchainManifestUrl = string.Empty;

    [ObservableProperty]
    private string _updateManifestUrl = string.Empty;

    [ObservableProperty]
    private string _status = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    [ObservableProperty]
    private string _newFolder = string.Empty;

    [ObservableProperty]
    private string _updateInfo = string.Empty;

    public SettingsViewModel(CoreHostService host, ThemeService theme)
    {
        _host = host;
        _themeService = theme;
    }

    public ObservableCollection<OutputRootDto> OutputRoots { get; } = new();

    public string[] Themes { get; } = { "system", "light", "dark" };

    public string[] Languages { get; } = { "system", "english", "russian" };

    public void Apply(SettingsDto settings)
    {
        MaxConcurrentTasks = settings.MaxConcurrentTasks;
        MaxPerHost = settings.MaxPerHost;
        MaterializeWindow = settings.MaterializeWindow;
        ProbeMaxItems = settings.ProbeMaxItems;
        NotificationsEnabled = settings.NotificationsEnabled;
        MinimizeToTray = settings.MinimizeToTray;
        Autostart = settings.Autostart;
        CheckUpdates = settings.CheckUpdatesOnStart;
        Theme = string.IsNullOrEmpty(settings.Theme) ? "system" : settings.Theme;
        Language = string.IsNullOrEmpty(settings.Language) ? "system" : settings.Language;
        ToolchainManifestUrl = settings.ToolchainManifestUrl;
        UpdateManifestUrl = settings.UpdateManifestUrl;
        ApplyLanguage(Language);
    }

    [RelayCommand]
    private async Task SaveAsync()
    {
        Error = string.Empty;
        try
        {
            var settings = new SettingsDto
            {
                MaxConcurrentTasks = MaxConcurrentTasks,
                MaxPerHost = MaxPerHost,
                MaterializeWindow = MaterializeWindow,
                ProbeMaxItems = ProbeMaxItems,
                NotificationsEnabled = NotificationsEnabled,
                MinimizeToTray = MinimizeToTray,
                Autostart = Autostart,
                CheckUpdatesOnStart = CheckUpdates,
                Theme = Theme,
                Language = Language,
                ToolchainManifestUrl = ToolchainManifestUrl,
                UpdateManifestUrl = UpdateManifestUrl,
            };
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.UpdateSettings(settings), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.Settings)
            {
                Apply(response.Settings);
            }
            _themeService.Apply(Theme);
            ApplyLanguage(Language);
            Windows.WindowsIntegration.SetAutostart(Autostart);
            Status = Localizer.Instance["settings.saved"];
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    public async Task LoadRootsAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.OutputRoots(), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.OutputRoots)
            {
                OutputRoots.Clear();
                foreach (var root in response.OutputRoots.Roots)
                {
                    OutputRoots.Add(root);
                }
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task AddRootAsync()
    {
        if (string.IsNullOrWhiteSpace(NewFolder))
        {
            return;
        }
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.AddOutputRoot(NewFolder.Trim()), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.OutputRoots)
            {
                OutputRoots.Clear();
                foreach (var root in response.OutputRoots.Roots)
                {
                    OutputRoots.Add(root);
                }
            }
            NewFolder = string.Empty;
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    [RelayCommand]
    private async Task CheckUpdatesAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.UpdateCheck(), CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.UpdateInfo)
            {
                var info = response.UpdateInfo;
                UpdateInfo = info.Available
                    ? $"{info.CurrentVersion} → {info.AvailableVersion}"
                    : $"{info.CurrentVersion} ({Localizer.Instance["settings.up_to_date"]})";
            }
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    private void ApplyLanguage(string language)
    {
        var code = language switch
        {
            "russian" => "ru",
            "english" => "en",
            _ => System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ru" ? "ru" : "en",
        };
        Localizer.Instance.SetLanguage(code);
    }
}
