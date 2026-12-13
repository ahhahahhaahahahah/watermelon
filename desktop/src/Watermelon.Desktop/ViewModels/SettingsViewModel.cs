using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Settings page: typed limits, appearance, language, folders, network,
/// download tools and application updates.
///
/// Validation happens in the core; the page shows the returned error code and
/// keeps the previous settings untouched. Secrets are write-only: the page
/// receives only the fact that a password exists, never the value.
///
/// The toolchain is not configured with a URL: the core resolves the newest
/// release of every tool from its upstream channel. The page only triggers the
/// update and renders the progress the core reports.
/// </summary>
public sealed partial class SettingsViewModel : ViewModelBase
{
    private static readonly char[] BypassSeparators = { ',', ';' };

    private readonly CoreHostService _host;
    private readonly ThemeService _themeService;

    // Fields the settings page does not edit are still round-tripped: a save
    // must never reset a value that another page or the core owns.
    private uint _keepToolchainSets = 3;
    private uint _logRetentionDays = 14;
    private string _defaultOutputRootId = string.Empty;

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
    private bool _checkToolchain = true;

    [ObservableProperty]
    private string _theme = "system";

    [ObservableProperty]
    private string _language = "system";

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

    [ObservableProperty]
    private string _proxyMode = "disabled";

    [ObservableProperty]
    private string _proxyScheme = "http";

    [ObservableProperty]
    private string _proxyHost = string.Empty;

    [ObservableProperty]
    private uint _proxyPort = 8080;

    [ObservableProperty]
    private string _proxyUsername = string.Empty;

    [ObservableProperty]
    private string _proxyPassword = string.Empty;

    [ObservableProperty]
    private bool _proxyHasPassword;

    [ObservableProperty]
    private bool _clearProxyPassword;

    [ObservableProperty]
    private string _proxyBypass = string.Empty;

    [ObservableProperty]
    private string _proxyStatus = string.Empty;

    [ObservableProperty]
    private string _impersonate = string.Empty;

    [ObservableProperty]
    private string _cookieMode = "disabled";

    [ObservableProperty]
    private string _activeCookieJar = string.Empty;

    [ObservableProperty]
    private string _cookieStatus = string.Empty;

    [ObservableProperty]
    private string _cookieBrowser = "chrome";

    [ObservableProperty]
    private string _cookieProfile = string.Empty;

    [ObservableProperty]
    private string _newCookiePath = string.Empty;

    [ObservableProperty]
    private string _toolchainSetId = string.Empty;

    [ObservableProperty]
    private string _toolchainHealth = string.Empty;

    [ObservableProperty]
    private string _toolchainCapabilities = string.Empty;

    [ObservableProperty]
    private string _toolchainStage = string.Empty;

    [ObservableProperty]
    private double _toolchainProgress;

    [ObservableProperty]
    private bool _isToolchainUpdating;

    [ObservableProperty]
    private string _toolchainStatus = string.Empty;

    public SettingsViewModel(CoreHostService host, ThemeService theme)
    {
        _host = host;
        _themeService = theme;
    }

    public ObservableCollection<OutputRootDto> OutputRoots { get; } = new();

    public ObservableCollection<CookieJarDto> CookieJars { get; } = new();

    public string[] Themes { get; } = { "system", "light", "dark" };

    public string[] Languages { get; } = { "system", "english", "russian" };

    public string[] ProxyModes { get; } = { "disabled", "manual" };

    public string[] ProxySchemes { get; } = { "http", "https", "socks5", "socks5h" };

    public string[] CookieModes { get; } = { "disabled", "jar" };

    public string[] Browsers { get; } =
        { "chrome", "edge", "firefox", "brave", "chromium", "opera", "vivaldi" };

    public bool IsProxyManual => ProxyMode == "manual";

    public bool HasToolchain => !string.IsNullOrEmpty(ToolchainSetId);

    partial void OnProxyModeChanged(string value)
    {
        OnPropertyChanged(nameof(IsProxyManual));
    }

    partial void OnToolchainSetIdChanged(string value)
    {
        OnPropertyChanged(nameof(HasToolchain));
    }

    public void Apply(SettingsDto settings)
    {
        MaxConcurrentTasks = settings.MaxConcurrentTasks;
        MaxPerHost = settings.MaxPerHost;
        MaterializeWindow = settings.MaterializeWindow;
        ProbeMaxItems = settings.ProbeMaxItems;
        _keepToolchainSets = settings.KeepToolchainSets;
        _logRetentionDays = settings.LogRetentionDays;
        _defaultOutputRootId = settings.DefaultOutputRootId;
        NotificationsEnabled = settings.NotificationsEnabled;
        MinimizeToTray = settings.MinimizeToTray;
        Autostart = settings.Autostart;
        CheckUpdates = settings.CheckUpdatesOnStart;
        CheckToolchain = settings.CheckToolchainOnStart;
        Theme = string.IsNullOrEmpty(settings.Theme) ? "system" : settings.Theme;
        Language = string.IsNullOrEmpty(settings.Language) ? "system" : settings.Language;
        UpdateManifestUrl = settings.UpdateManifestUrl;
        var network = settings.Network;
        if (network is not null)
        {
            CookieMode = string.IsNullOrEmpty(network.CookieMode) ? "disabled" : network.CookieMode;
            ActiveCookieJar = network.CookieJarId;
            Impersonate = network.Impersonate;
            var proxy = network.Proxy;
            if (proxy is not null)
            {
                ProxyMode = string.IsNullOrEmpty(proxy.Mode) ? "disabled" : proxy.Mode;
                ProxyScheme = string.IsNullOrEmpty(proxy.Scheme) ? "http" : proxy.Scheme;
                ProxyHost = proxy.Host;
                ProxyPort = proxy.Port == 0 ? 8080 : proxy.Port;
                ProxyUsername = proxy.Username;
                ProxyHasPassword = proxy.HasPassword;
                ProxyBypass = string.Join(", ", proxy.Bypass);
            }
        }
        ProxyPassword = string.Empty;
        ClearProxyPassword = false;
        ApplyLanguage(Language);
    }

    [RelayCommand]
    private async Task SaveAsync()
    {
        Error = string.Empty;
        try
        {
            var network = new NetworkSettingsDto
            {
                Proxy = new NetworkProxyDto
                {
                    Mode = ProxyMode,
                    Scheme = ProxyScheme,
                    Host = ProxyHost.Trim(),
                    Port = ProxyPort,
                    Username = ProxyUsername.Trim(),
                    HasPassword = ProxyHasPassword,
                },
                CookieMode = CookieMode,
                CookieJarId = ActiveCookieJar,
                Impersonate = Impersonate.Trim(),
            };
            foreach (var entry in ProxyBypass.Split(
                         BypassSeparators,
                         StringSplitOptions.RemoveEmptyEntries))
            {
                var trimmed = entry.Trim();
                if (trimmed.Length > 0)
                {
                    network.Proxy.Bypass.Add(trimmed);
                }
            }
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
                CheckToolchainOnStart = CheckToolchain,
                KeepToolchainSets = _keepToolchainSets,
                LogRetentionDays = _logRetentionDays,
                DefaultOutputRootId = _defaultOutputRootId,
                Theme = Theme,
                Language = Language,
                UpdateManifestUrl = UpdateManifestUrl,
                Network = network,
            };
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                        Requests.UpdateSettings(settings, ProxyPassword, ClearProxyPassword),
                        CancellationToken.None)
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
    private async Task TestProxyAsync()
    {
        ProxyStatus = string.Empty;
        try
        {
            var proxy = new NetworkProxyDto
            {
                Mode = "manual",
                Scheme = ProxyScheme,
                Host = ProxyHost.Trim(),
                Port = ProxyPort,
                Username = ProxyUsername.Trim(),
                HasPassword = ProxyHasPassword,
            };
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                        Requests.NetworkTest(proxy, ProxyPassword),
                        CancellationToken.None)
                    .ConfigureAwait(false));
            if (response.KindCase == Response.KindOneofCase.NetworkTest)
            {
                var test = response.NetworkTest;
                ProxyStatus = test.Ok
                    ? Localizer.Instance.Format("settings.proxy_ok", test.LatencyMs)
                    : $"{Localizer.Instance["settings.proxy_failed"]}: {test.Error}";
            }
        }
        catch (Exception error)
        {
            ProxyStatus = error.Message;
        }
    }

    [RelayCommand]
    public async Task LoadCookiesAsync()
    {
        CookieStatus = string.Empty;
        try
        {
            ApplyCookies(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Cookies(), CancellationToken.None)
                    .ConfigureAwait(false)));
        }
        catch (Exception error)
        {
            CookieStatus = error.Message;
        }
    }

    [RelayCommand]
    private async Task CollectCookiesAsync()
    {
        CookieStatus = string.Empty;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                        Requests.CollectCookies(CookieBrowser, CookieProfile.Trim()),
                        CancellationToken.None)
                    .ConfigureAwait(false));
            ApplyCookies(response);
            CookieMode = "jar";
        }
        catch (Exception error)
        {
            CookieStatus = error.Message;
        }
    }

    [RelayCommand]
    private async Task ImportCookiesAsync()
    {
        if (string.IsNullOrWhiteSpace(NewCookiePath))
        {
            return;
        }
        CookieStatus = string.Empty;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                        Requests.ImportCookies(NewCookiePath.Trim()),
                        CancellationToken.None)
                    .ConfigureAwait(false));
            ApplyCookies(response);
            CookieMode = "jar";
            NewCookiePath = string.Empty;
        }
        catch (Exception error)
        {
            CookieStatus = error.Message;
        }
    }

    [RelayCommand]
    private async Task UseCookieAsync(CookieJarDto? jar)
    {
        if (jar is null)
        {
            return;
        }
        ActiveCookieJar = jar.Id;
        CookieMode = "jar";
        await SaveAsync();
    }

    [RelayCommand]
    private async Task DeleteCookieAsync(CookieJarDto? jar)
    {
        if (jar is null)
        {
            return;
        }
        CookieStatus = string.Empty;
        try
        {
            ApplyCookies(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.DeleteCookieJar(jar.Id), CancellationToken.None)
                    .ConfigureAwait(false)));
        }
        catch (Exception error)
        {
            CookieStatus = error.Message;
        }
    }

    private void ApplyCookies(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.Cookies)
        {
            return;
        }
        var list = response.Cookies;
        CookieJars.Clear();
        foreach (var jar in list.Jars)
        {
            CookieJars.Add(jar);
        }
        ActiveCookieJar = list.ActiveJarId;
        CookieStatus = list.Jars.Count == 0
            ? Localizer.Instance["settings.cookies_empty"]
            : string.Empty;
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

    /// <summary>Loads the active toolchain set and its capabilities.</summary>
    [RelayCommand]
    public async Task LoadToolchainAsync()
    {
        try
        {
            ApplyToolchain(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Tools(), CancellationToken.None)
                    .ConfigureAwait(false)));
        }
        catch (Exception error)
        {
            ToolchainStatus = error.Message;
        }
    }

    /// <summary>Asks the core to resolve and install the newest toolchain.</summary>
    [RelayCommand]
    private async Task UpdateToolchainAsync()
    {
        IsToolchainUpdating = true;
        ToolchainProgress = 0;
        ToolchainStage = string.Empty;
        ToolchainStatus = Localizer.Instance["settings.toolchain_updating"];
        try
        {
            var response = await _host.CallAsync(Requests.InstallTools(), CancellationToken.None)
                .ConfigureAwait(false);
            Responses.EnsureSuccess(response);
        }
        catch (Exception error)
        {
            ToolchainStatus = error.Message;
            IsToolchainUpdating = false;
        }
    }

    private void ApplyToolchain(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.Tools)
        {
            return;
        }
        var list = response.Tools;
        var active = list.Sets.FirstOrDefault(set => set.SetId == list.ActiveSetId);
        ToolchainSetId = active?.SetId ?? string.Empty;
        ToolchainHealth = active?.Health ?? string.Empty;
        ToolchainCapabilities = active is null
            ? string.Empty
            : string.Join(", ", active.Capabilities);
    }

    /// <summary>Routes toolchain events to the settings card.</summary>
    public void HandleEvent(Event value)
    {
        switch (value.KindCase)
        {
            case Event.KindOneofCase.ToolchainInstallProgress:
                var progress = value.ToolchainInstallProgress;
                ToolchainStage = string.IsNullOrEmpty(progress.Component)
                    ? progress.Stage
                    : $"{progress.Stage}: {progress.Component}";
                if (progress.HasTotal && progress.Total > 0)
                {
                    ToolchainProgress = Math.Clamp(
                        progress.Downloaded * 100.0 / progress.Total,
                        0,
                        100);
                }
                if (!string.IsNullOrEmpty(progress.Error))
                {
                    ToolchainStatus = progress.Error;
                    IsToolchainUpdating = false;
                }
                if (progress.Stage is "completed" or "failed")
                {
                    IsToolchainUpdating = false;
                    if (progress.Stage == "completed")
                    {
                        ToolchainStatus = Localizer.Instance["settings.toolchain_ready"];
                        _ = LoadToolchainAsync();
                    }
                }
                break;
            case Event.KindOneofCase.ToolchainChanged:
                _ = LoadToolchainAsync();
                break;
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
