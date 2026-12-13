using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;

namespace Watermelon.Desktop.ViewModels;

/// <summary>
/// Settings page.
///
/// Every control applies its value immediately. The page sends a settings patch
/// carrying only the fields the user changed, so two clients cannot overwrite
/// each other's unrelated settings and internal values never travel through the
/// UI. Validation stays in the core: a rejected patch is shown and the page
/// reloads the stored state, so a control never keeps a value the core refused.
///
/// Proxy and cookies are switches over the same stored configuration. Turning a
/// switch off keeps the endpoint and the selected jar, so enabling it again
/// restores the previous configuration.
/// </summary>
public sealed partial class SettingsViewModel : ViewModelBase, IDisposable
{
    private static readonly char[] BypassSeparators = { ',', ';' };

    private readonly CoreHostService _host;
    private readonly ThemeService _themeService;
    private readonly SemaphoreSlim _persist = new(1, 1);
    private int _writeVersion;
    private bool _applying;
    private bool _disposed;

    [ObservableProperty]
    private uint _maxConcurrentTasks = 3;

    [ObservableProperty]
    private uint _maxPerHost = 2;

    [ObservableProperty]
    private uint _materializeWindow = 200;

    [ObservableProperty]
    private uint _probeMaxItems = 20000;

    [ObservableProperty]
    private bool _autostart;

    [ObservableProperty]
    private SettingOption? _selectedTheme;

    [ObservableProperty]
    private SettingOption? _selectedLanguage;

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

    public ObservableCollection<OutputRootDto> OutputRoots { get; } = new();

    public ObservableCollection<CookieJarDto> CookieJars { get; } = new();

    public ObservableCollection<SettingOption> Themes { get; }

    public ObservableCollection<SettingOption> Languages { get; }

    public string[] ProxySchemes { get; } = { "http", "https", "socks5", "socks5h" };

    public string[] Browsers { get; } =
        { "chrome", "edge", "firefox", "brave", "chromium", "opera", "vivaldi" };

    /// <summary>Applies a settings snapshot received from the core.</summary>
    public void Apply(SettingsDto settings)
    {
        _applying = true;
        try
        {
            MaxConcurrentTasks = settings.MaxConcurrentTasks;
            MaxPerHost = settings.MaxPerHost;
            MaterializeWindow = settings.MaterializeWindow;
            ProbeMaxItems = settings.ProbeMaxItems;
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
        }
        finally
        {
            _applying = false;
        }
        ApplyLanguage(SelectedLanguage?.Value ?? "system");
    }

    public override void RefreshLocalization()
    {
        Relabel(Themes, "settings.theme.");
        Relabel(Languages, "settings.language.");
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

    partial void OnMaxConcurrentTasksChanged(uint value) =>
        Persist(new SettingsPatch { MaxConcurrentTasks = value });

    partial void OnMaxPerHostChanged(uint value) =>
        Persist(new SettingsPatch { MaxPerHost = value });

    partial void OnMaterializeWindowChanged(uint value) =>
        Persist(new SettingsPatch { MaterializeWindow = value });

    partial void OnProbeMaxItemsChanged(uint value) =>
        Persist(new SettingsPatch { ProbeMaxItems = value });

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

    partial void OnProxyEnabledChanged(bool value) => PersistNetwork();

    partial void OnCookiesEnabledChanged(bool value) => PersistNetwork();

    partial void OnProxySchemeChanged(string value) => PersistNetwork();

    partial void OnProxyHostChanged(string value) => PersistNetwork();

    partial void OnProxyPortChanged(uint value) => PersistNetwork();

    partial void OnProxyUsernameChanged(string value) => PersistNetwork();

    partial void OnProxyBypassChanged(string value) => PersistNetwork();

    partial void OnImpersonateChanged(string value) => PersistNetwork();

    partial void OnProxyPasswordChanged(string value)
    {
        if (_applying || string.IsNullOrEmpty(value))
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { Network = BuildNetwork() }, value);
    }

    partial void OnClearProxyPasswordChanged(bool value)
    {
        if (_applying || !value)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { Network = BuildNetwork() }, clearPassword: true);
    }

    private void Persist(SettingsPatch patch)
    {
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(patch);
    }

    private void PersistNetwork(string password = "", bool clearPassword = false)
    {
        if (_applying)
        {
            return;
        }
        _ = PersistAsync(new SettingsPatch { Network = BuildNetwork() }, password, clearPassword);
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
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => Error = error.Message);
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
            await Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(() => Error = error.Message);
        }
    }

    private NetworkSettingsDto BuildNetwork()
    {
        var proxy = new NetworkProxyDto
        {
            Mode = ProxyEnabled ? "manual" : "disabled",
            Scheme = ProxyScheme,
            Host = ProxyHost.Trim(),
            Port = ProxyPort,
            Username = ProxyUsername.Trim(),
            HasPassword = ProxyHasPassword,
        };
        foreach (var entry in ProxyBypass.Split(
                     BypassSeparators,
                     StringSplitOptions.RemoveEmptyEntries))
        {
            var trimmed = entry.Trim();
            if (trimmed.Length > 0)
            {
                proxy.Bypass.Add(trimmed);
            }
        }
        return new NetworkSettingsDto
        {
            Proxy = proxy,
            CookieMode = CookiesEnabled ? "jar" : "disabled",
            CookieJarId = ActiveCookieJar,
            Impersonate = Impersonate.Trim(),
        };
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
                    );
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
                    ));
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
                    );
            ApplyCookies(response);
            SetCookiesEnabled(true);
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
                    );
            ApplyCookies(response);
            SetCookiesEnabled(true);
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
        SetCookiesEnabled(true);
        await PersistAsync(new SettingsPatch { Network = BuildNetwork() });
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
                    ));
        }
        catch (Exception error)
        {
            CookieStatus = error.Message;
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
        if (string.IsNullOrEmpty(list.ActiveJarId))
        {
            SetCookiesEnabled(false);
        }
    }

    [RelayCommand]
    public async Task LoadRootsAsync()
    {
        try
        {
            ApplyRoots(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.OutputRoots(), CancellationToken.None)
                    ));
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    /// <summary>Adds an output folder selected through the folder picker.</summary>
    [RelayCommand]
    private async Task AddRootAsync(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return;
        }
        Error = string.Empty;
        try
        {
            ApplyRoots(Responses.EnsureSuccess(
                await _host.CallAsync(Requests.AddOutputRoot(path), CancellationToken.None)
                    ));
        }
        catch (Exception error)
        {
            Error = error.Message;
        }
    }

    private void ApplyRoots(Response response)
    {
        if (response.KindCase != Response.KindOneofCase.OutputRoots)
        {
            return;
        }
        OutputRoots.Clear();
        foreach (var root in response.OutputRoots.Roots)
        {
            OutputRoots.Add(root);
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

    public void Dispose()
    {
        _disposed = true;
        _persist.Dispose();
    }
}
