using System.Collections.ObjectModel;
using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Models;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Settings page.
///
/// Every control applies its value immediately. The page sends a settings patch
/// carrying only the fields the user changed, so two clients cannot overwrite
/// each other's unrelated settings and internal values never travel through the
/// UI. Theme, language, proxy, cookies and quick download defaults are separate
/// blocks: changing one never rewrites another. Validation stays in the core: a
/// rejected patch is shown and the page reloads the stored state, so a control
/// never keeps a value the core refused.
///
/// Proxy and cookies are switches over the same stored configuration. Turning a
/// switch off keeps the endpoint and the selected jar, so enabling it again
/// restores the previous configuration. The switch expresses intent, not a
/// guarantee that the route or the jar exists: a download falls back to a direct
/// connection when the proxy is not configured and to no cookies when no jar is
/// selected.
/// </summary>
public sealed partial class SettingsViewModel : ViewModelBase, IDisposable
{
    private static readonly char[] BypassSeparators = { ',', ';' };

    private readonly CoreHostService _host;
    private readonly ThemeService _themeService;
    private readonly SemaphoreSlim _persist = new(1, 1);
    private int _writeVersion;
    private bool _applying;
    private bool _networkLoaded;
    private bool _disposed;
    private UpdateStatusDto? _lastUpdate;

    [ObservableProperty]
    private bool _autostart;

    [ObservableProperty]
    private SettingOption? _selectedTheme;

    [ObservableProperty]
    private SettingOption? _selectedLanguage;

    [ObservableProperty]
    private string _outputRootPath = string.Empty;

    [ObservableProperty]
    private bool _proxyEnabled;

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
    private bool _cookiesEnabled;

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
    private string _updateStatus = string.Empty;

    [ObservableProperty]
    private bool _isCheckingUpdates;

    [ObservableProperty]
    private bool _quickFixedQuality;

    [ObservableProperty]
    private SettingOption? _selectedQuickHeight;

    [ObservableProperty]
    private bool _quickRemoveAds;

    [ObservableProperty]
    private string _installedVersion = string.Empty;

    [ObservableProperty]
    private string _logsPath = string.Empty;

    [ObservableProperty]
    private string _error = string.Empty;

    public SettingsViewModel(CoreHostService host, ThemeService theme)
    {
        _host = host;
        _themeService = theme;
        Themes = new ObservableCollection<SettingOption>
        {
            new("system", Localizer.Instance["settings.theme.system"]),
            new("light", Localizer.Instance["settings.theme.light"]),
            new("dark", Localizer.Instance["settings.theme.dark"]),
        };
        Languages = new ObservableCollection<SettingOption>
        {
            new("system", Localizer.Instance["settings.language.system"]),
            new("english", Localizer.Instance["settings.language.english"]),
            new("russian", Localizer.Instance["settings.language.russian"]),
        };
        _selectedTheme = Themes[0];
        _selectedLanguage = Languages[0];
    }

    public ObservableCollection<CookieJarRow> CookieJars { get; } = new();

    public ObservableCollection<SettingOption> Themes { get; }

    public ObservableCollection<SettingOption> Languages { get; }

    /// <summary>Video heights a quick download can be pinned to.</summary>
    public ObservableCollection<SettingOption> QuickHeights { get; } = new();

    public string[] ProxySchemes { get; } = { "http", "https", "socks5", "socks5h" };

    public string[] Browsers { get; } =
        { "chrome", "edge", "firefox", "brave", "chromium", "opera", "vivaldi" };

    /// <summary>Applies a settings snapshot received from the core.</summary>
    public void Apply(SettingsDto settings)
    {
        _applying = true;
        try
        {
            Autostart = settings.Autostart;
            SelectedTheme = Find(Themes, settings.Theme);
            SelectedLanguage = Find(Languages, settings.Language);
            var network = settings.Network ?? new NetworkSettingsDto();
            var proxy = network.Proxy ?? new NetworkProxyDto();
            ProxyEnabled = proxy.Mode == "manual";
            ProxyScheme = string.IsNullOrEmpty(proxy.Scheme) ? "http" : proxy.Scheme;
            ProxyHost = proxy.Host;
            ProxyPort = proxy.Port == 0 ? 8080 : proxy.Port;
            ProxyUsername = proxy.Username;
            ProxyHasPassword = proxy.HasPassword;
            ProxyBypass = string.Join(", ", proxy.Bypass);
            CookiesEnabled = network.CookieMode == "jar";
            ActiveCookieJar = network.CookieJarId;
            Impersonate = network.Impersonate;
            ProxyPassword = string.Empty;
            ClearProxyPassword = false;
            QuickFixedQuality = settings.QuickDownloadFixedQuality;
            QuickRemoveAds = settings.QuickDownloadRemoveAds;
            if (settings.QuickDownloadHeight > 0)
            {
                SelectQuickHeight(settings.QuickDownloadHeight);
            }
            _networkLoaded = true;
        }
        finally
        {
            _applying = false;
        }
        ApplyLanguage(SelectedLanguage?.Value ?? "system");
    }

    /// <summary>
    /// Publishes the video heights the core accepts.
    ///
    /// The catalog owns the list, so a change in the supported presets reaches
    /// the page without a client change. The current selection survives a
    /// rebuild, and a stored height that is not in the catalog is kept.
    /// </summary>
    public void ApplyOptionsCatalog(DownloadOptionsCatalogDto? catalog)
    {
        if (catalog is null || catalog.VideoHeights.Count == 0)
        {
            return;
        }
        var values = catalog.VideoHeights
            .Where(height => height > 0)
            .Select(height => new SettingOption(
                height.ToString(CultureInfo.InvariantCulture),
                $"{height}p"))
            .ToList();
        if (values
            .Select(option => option.Value)
            .SequenceEqual(QuickHeights.Select(option => option.Value)))
        {
            return;
        }
        var current = SelectedQuickHeight?.Value;
        _applying = true;
        try
        {
            QuickHeights.Clear();
            foreach (var option in values)
            {
                QuickHeights.Add(option);
            }
            SelectedQuickHeight = QuickHeights.FirstOrDefault(option => option.Value == current)
                ?? QuickHeights.FirstOrDefault();
        }
        finally
        {
            _applying = false;
        }
    }

    /// <summary>Records the running application version shown in the update block.</summary>
    public void ApplySystemInfo(SystemInfoDto info)
    {
        InstalledVersion = info.CoreVersion;
        LogsPath = info.LogsDir;
        RenderUpdate();
    }

    public async Task LoadSystemInfoAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.SystemInfo(), CancellationToken.None));
            if (response.KindCase == Response.KindOneofCase.SystemInfo)
            {
                ApplySystemInfo(response.SystemInfo);
            }
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    public override void RefreshLocalization()
    {
        Relabel(Themes, "settings.theme.");
        Relabel(Languages, "settings.language.");
        foreach (var jar in CookieJars)
        {
            jar.RefreshLocalization();
        }
        RenderUpdate();
        base.RefreshLocalization();
    }

    private static void Relabel(IEnumerable<SettingOption> options, string prefix)
    {
        foreach (var option in options)
        {
            option.Label = Localizer.Instance[prefix + option.Value];
        }
    }

    private static SettingOption Find(ObservableCollection<SettingOption> options, string value)
    {
        foreach (var option in options)
        {
            if (option.Value == value)
            {
                return option;
            }
        }
        return options[0];
    }

    /// <summary>
    /// Selects a height in the quick download list, adding it when the catalog
    /// does not offer it. A stored value must survive a catalog that arrives
    /// after the settings snapshot.
    /// </summary>
    private void SelectQuickHeight(uint height)
    {
        var value = height.ToString(CultureInfo.InvariantCulture);
        var option = QuickHeights.FirstOrDefault(item => item.Value == value);
        if (option is null)
        {
            option = new SettingOption(value, $"{value}p");
            QuickHeights.Add(option);
        }
        SelectedQuickHeight = option;
    }

    partial void OnAutostartChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = PersistAutostartAsync(value);
    }

    partial void OnSelectedThemeChanged(SettingOption? value)
    {
        if (value is null)
        {
            return;
        }
        _themeService.Apply(value.Value);
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { Theme = value.Value });
    }

    partial void OnSelectedLanguageChanged(SettingOption? value)
    {
        if (value is null)
        {
            return;
        }
        ApplyLanguage(value.Value);
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { Language = value.Value });
    }

    partial void OnQuickFixedQualityChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { QuickDownloadFixedQuality = value });
    }

    partial void OnQuickRemoveAdsChanged(bool value)
    {
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { QuickDownloadRemoveAds = value });
    }

    partial void OnSelectedQuickHeightChanged(SettingOption? value)
    {
        if (_applying
            || value is null
            || !uint.TryParse(value.Value, out var height))
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { QuickDownloadHeight = height });
    }

    partial void OnProxyEnabledChanged(bool value) => _ = PersistProxyAsync();

    partial void OnCookiesEnabledChanged(bool value) => _ = PersistCookiesAsync();

    partial void OnProxySchemeChanged(string value) => _ = PersistProxyAsync();

    partial void OnProxyHostChanged(string value) => _ = PersistProxyAsync();

    partial void OnProxyPortChanged(uint value) => _ = PersistProxyAsync();

    partial void OnProxyUsernameChanged(string value) => _ = PersistProxyAsync();

    partial void OnProxyBypassChanged(string value) => _ = PersistProxyAsync();

    partial void OnImpersonateChanged(string value) => _ = PersistImpersonateAsync();

    partial void OnProxyPasswordChanged(string value)
    {
        if (_applying || string.IsNullOrEmpty(value))
        {
            return;
        }
        _ = PersistProxyAsync(value);
    }

    partial void OnClearProxyPasswordChanged(bool value)
    {
        if (_applying || !value)
        {
            return;
        }
        _ = PersistProxyAsync(clearPassword: true);
    }

    /// <summary>
    /// Sends only the proxy block.
    ///
    /// The page never assembles a full network snapshot: a patch that carried
    /// every field would rewrite the cookie selection whenever the theme, the
    /// language or a quick download default changed.
    /// </summary>
    private Task PersistProxyAsync(string password = "", bool clearPassword = false)
    {
        if (_applying || !_networkLoaded)
        {
            return Task.CompletedTask;
        }
        return PersistAsync(
            new SettingsPatch { Proxy = BuildProxyPatch() },
            password,
            clearPassword);
    }

    /// <summary>Sends only the cookie selection.</summary>
    private Task PersistCookiesAsync()
    {
        if (_applying || !_networkLoaded)
        {
            return Task.CompletedTask;
        }
        return PersistAsync(new SettingsPatch { Cookies = BuildCookiePatch() });
    }

    /// <summary>Sends only the browser impersonation target.</summary>
    private Task PersistImpersonateAsync()
    {
        if (_applying || !_networkLoaded)
        {
            return Task.CompletedTask;
        }
        return PersistAsync(new SettingsPatch { Impersonate = Impersonate.Trim() });
    }

    private async Task PersistAutostartAsync(bool value)
    {
        var applied = await PersistAsync(new SettingsPatch { Autostart = value });
        if (applied)
        {
            Windows.WindowsIntegration.SetAutostart(value);
        }
    }

    /// <summary>
    /// Sends a patch and applies the returned snapshot.
    ///
    /// Patches are serialized and only the newest response is applied: a slow
    /// answer to an older patch must not overwrite a value the user changed
    /// afterwards. A rejected patch reloads the stored state.
    /// </summary>
    private async Task<bool> PersistAsync(
        SettingsPatch patch,
        string password = "",
        bool clearPassword = false)
    {
        if (_disposed)
        {
            return false;
        }
        var version = Interlocked.Increment(ref _writeVersion);
        Error = string.Empty;
        var acquired = false;
        try
        {
            await _persist.WaitAsync();
            acquired = true;
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(
                        Requests.SettingsPatch(patch, password, clearPassword),
                        CancellationToken.None)
                    );
            if (version == _writeVersion && response.KindCase == Response.KindOneofCase.Settings)
            {
                await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(
                    () => Apply(response.Settings));
            }
            return true;
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => SetError(error));
            await ReloadAsync();
            return false;
        }
        finally
        {
            if (acquired && !_disposed)
            {
                _persist.Release();
            }
        }
    }

    /// <summary>
    /// Reloads the stored settings after a rejected patch.
    ///
    /// A newer patch may already be queued, so the reload is skipped when the
    /// write generation moved on.
    /// </summary>
    private async Task ReloadAsync()
    {
        var version = _writeVersion;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Settings(), CancellationToken.None)
                    );
            if (version == _writeVersion && response.KindCase == Response.KindOneofCase.Settings)
            {
                await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(
                    () => Apply(response.Settings));
            }
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => SetError(error));
        }
    }

    /// <summary>Re-reads the stored settings after an operation changed them.</summary>
    private async Task RefreshSettingsAsync()
    {
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Settings(), CancellationToken.None));
            if (response.KindCase == Response.KindOneofCase.Settings)
            {
                await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(
                    () => Apply(response.Settings));
            }
        }
        catch (Exception error)
        {
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => SetError(error));
        }
    }

    private NetworkProxyPatch BuildProxyPatch()
    {
        var patch = new NetworkProxyPatch
        {
            Enabled = ProxyEnabled,
            Scheme = ProxyScheme,
            Host = ProxyHost.Trim(),
            Port = ProxyPort,
            Username = ProxyUsername.Trim(),
        };
        foreach (var entry in ProxyBypass.Split(
                     BypassSeparators,
                     StringSplitOptions.RemoveEmptyEntries))
        {
            var trimmed = entry.Trim();
            if (trimmed.Length > 0)
            {
                patch.Bypass.Add(trimmed);
            }
        }
        return patch;
    }

    private CookieSelectionPatch BuildCookiePatch() => new()
    {
        Enabled = CookiesEnabled,
        JarId = ActiveCookieJar,
    };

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
                    );
            if (response.KindCase == Response.KindOneofCase.NetworkTest)
            {
                var test = response.NetworkTest;
                ProxyStatus = test.Ok
                    ? Localizer.Instance.Format("settings.proxy_ok", test.LatencyMs)
                    : DescribeProxyFailure(test.Error);
            }
        }
        catch (Exception error)
        {
            ProxyStatus = ErrorMessage.Describe(error);
        }
    }

    /// <summary>
    /// Turns a failed proxy test into an actionable sentence.
    ///
    /// The transport reports a status or a connection error; the user needs to
    /// know whether the credentials or the address is wrong.
    /// </summary>
    private static string DescribeProxyFailure(string error)
    {
        var message = error.ToLowerInvariant();
        if (message.Contains("407")
            || message.Contains("authentication")
            || message.Contains("authorization")
            || message.Contains("proxy requires"))
        {
            return Localizer.Instance["error.proxy.auth"];
        }
        return Localizer.Instance["error.proxy.unreachable"];
    }

    [RelayCommand]
    public async Task LoadCookiesAsync()
    {
        CookieStatus = string.Empty;
        try
        {
            ApplyCookies(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.Cookies(), CancellationToken.None)
                    ));
        }
        catch (Exception error)
        {
            CookieStatus = ErrorMessage.Describe(error);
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
                    );
            ApplyCookies(response);
            SetCookiesEnabled(true);
            await RefreshSettingsAsync();
        }
        catch (Exception error)
        {
            CookieStatus = ErrorMessage.Describe(error);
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
                    );
            ApplyCookies(response);
            SetCookiesEnabled(true);
            NewCookiePath = string.Empty;
            await RefreshSettingsAsync();
        }
        catch (Exception error)
        {
            CookieStatus = ErrorMessage.Describe(error);
        }
    }

    [RelayCommand]
    private async Task UseCookieAsync(CookieJarRow? jar)
    {
        if (jar is null)
        {
            return;
        }
        ActiveCookieJar = jar.Id;
        foreach (var row in CookieJars)
        {
            row.IsActive = row.Id == jar.Id;
        }
        SetCookiesEnabled(true);
        await PersistCookiesAsync();
    }

    [RelayCommand]
    private async Task DeleteCookieAsync(CookieJarRow? jar)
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
                    ));
            await RefreshSettingsAsync();
        }
        catch (Exception error)
        {
            CookieStatus = ErrorMessage.Describe(error);
        }
    }

    /// <summary>Updates the cookies switch without sending a patch.</summary>
    private void SetCookiesEnabled(bool enabled)
    {
        _applying = true;
        try
        {
            CookiesEnabled = enabled;
        }
        finally
        {
            _applying = false;
        }
    }

    /// <summary>
    /// Reconciles cookie rows by id.
    ///
    /// Rows are updated in place instead of being rebuilt, so the button under
    /// the pointer keeps its visual tree and its press transition. The active
    /// row always comes from the core, never from a local guess.
    /// </summary>
    private void ApplyCookies(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.Cookies)
        {
            return;
        }
        var list = response.Cookies;
        var seen = new HashSet<string>();
        foreach (var dto in list.Jars)
        {
            seen.Add(dto.Id);
            var row = CookieJars.FirstOrDefault(item => item.Id == dto.Id);
            if (row is null)
            {
                CookieJars.Add(new CookieJarRow(dto));
            }
            else
            {
                row.Update(dto);
            }
        }
        for (var index = CookieJars.Count - 1; index >= 0; index--)
        {
            if (!seen.Contains(CookieJars[index].Id))
            {
                CookieJars.RemoveAt(index);
            }
        }
        ActiveCookieJar = list.ActiveJarId;
        CookieStatus = CookieJars.Count == 0
            ? Localizer.Instance["settings.cookies_empty"]
            : string.IsNullOrEmpty(ActiveCookieJar)
                ? Localizer.Instance["settings.cookies_none_active"]
                : string.Empty;
    }

    [RelayCommand]
    public async Task LoadOutputRootAsync()
    {
        try
        {
            ApplyOutputRootResponse(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.OutputRoot(), CancellationToken.None)
                    ));
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    /// <summary>Applies the output root carried by a snapshot.</summary>
    public void ApplyOutputRoot(OutputRootDto? root)
    {
        OutputRootPath = root?.Path ?? string.Empty;
    }

    /// <summary>Selects the only output folder through the folder picker.</summary>
    [RelayCommand]
    private async Task ChangeOutputRootAsync(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return;
        }
        Error = string.Empty;
        try
        {
            ApplyOutputRootResponse(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.SetOutputRoot(path), CancellationToken.None)
                    ));
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    private void ApplyOutputRootResponse(Response response)
    {
        if (response.KindCase == Response.KindOneofCase.OutputRoot)
        {
            OutputRootPath = response.OutputRoot.Path;
        }
    }

    /// <summary>
    /// Opens the log folder from the desktop process.
    ///
    /// The folder path comes from the core, so a headless run with a custom data
    /// directory still points at the real logs. Opening it here, instead of
    /// asking the daemon, keeps the window in front: a folder launched by a
    /// background process can land behind the application.
    /// </summary>
    [RelayCommand]
    private async Task OpenLogsAsync()
    {
        Error = string.Empty;
        try
        {
            if (string.IsNullOrEmpty(LogsPath))
            {
                await LoadSystemInfoAsync();
            }
            var path = LogsPath;
            if (string.IsNullOrEmpty(path))
            {
                Error = Localizer.Instance["error.logs.open"];
                return;
            }
            await Task.Run(() => Windows.WindowsIntegration.OpenFolder(path));
        }
        catch (Exception error)
        {
            SetError(error);
        }
    }

    /// <summary>
    /// Starts the update pass.
    ///
    /// The core checks and installs in the same pass; the button never asks for
    /// a confirmation and progress arrives as events.
    /// </summary>
    [RelayCommand]
    private async Task CheckUpdatesAsync()
    {
        if (IsCheckingUpdates)
        {
            return;
        }
        Error = string.Empty;
        IsCheckingUpdates = true;
        try
        {
            var response = Responses.EnsureSuccess(
                await _host.CallAsync(Requests.RunUpdates(), CancellationToken.None)
                    );
            if (response.KindCase == Response.KindOneofCase.UpdateStatus)
            {
                ApplyUpdate(response.UpdateStatus);
            }
        }
        catch (Exception error)
        {
            IsCheckingUpdates = false;
            SetError(error);
        }
    }

    /// <summary>Renders a status pushed by the core.</summary>
    public void ApplyUpdate(UpdateStatusDto status)
    {
        _lastUpdate = status.Clone();
        RenderUpdate();
    }

    /// <summary>
    /// Renders the update block.
    ///
    /// The installed version is always the first line, so the block answers
    /// "what is running" even before a release check happens. A healthy
    /// toolchain is silent: only a missing, outdated or broken one is reported.
    /// Every failure is a code, translated here into a sentence.
    /// </summary>
    private void RenderUpdate()
    {
        var status = _lastUpdate;
        IsCheckingUpdates = status is not null && status.State is "checking"
            or "downloading_application" or "installing_toolchain" or "restarting";

        var parts = new List<string>();
        if (!string.IsNullOrEmpty(InstalledVersion))
        {
            parts.Add(Localizer.Instance.Format("settings.update_installed", InstalledVersion));
        }
        if (status is null)
        {
            UpdateStatus = string.Join("\n", parts);
            return;
        }

        var reportedError = false;
        if (status.Application is { } application)
        {
            if (!string.IsNullOrEmpty(application.Error))
            {
                parts.Add(Localizer.Instance.Format(
                    "settings.update_app_error",
                    ErrorMessage.ForCode(application.Error)));
                reportedError = true;
            }
            else if (application.UpdateAvailable)
            {
                parts.Add(Localizer.Instance.Format(
                    "settings.update_app_available",
                    application.CurrentVersion,
                    application.AvailableVersion));
            }
        }
        if (status.Toolchain is { } toolchain)
        {
            if (!string.IsNullOrEmpty(toolchain.Error))
            {
                parts.Add(Localizer.Instance.Format(
                    "settings.update_tools_error",
                    ErrorMessage.ForCode(toolchain.Error)));
                reportedError = true;
            }
            else if (!toolchain.Installed)
            {
                parts.Add(Localizer.Instance["settings.update_tools_missing"]);
            }
            else if (toolchain.UpdateAvailable)
            {
                parts.Add(Localizer.Instance.Format(
                    "settings.update_tools_available",
                    string.Join(", ", toolchain.ChangedComponents)));
            }
        }
        if (!reportedError && !string.IsNullOrEmpty(status.RestartError))
        {
            parts.Add(Localizer.Instance.Format(
                "settings.update_app_error",
                ErrorMessage.ForCode(status.RestartError)));
            reportedError = true;
        }
        if (!reportedError && !string.IsNullOrEmpty(status.Error))
        {
            parts.Add(ErrorMessage.ForCode(status.Error));
        }
        UpdateStatus = string.Join("\n", parts);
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

    private void SetError(Exception error)
    {
        Error = ErrorMessage.Describe(error);
    }

    public void Dispose()
    {
        _disposed = true;
        _persist.Dispose();
    }
}
