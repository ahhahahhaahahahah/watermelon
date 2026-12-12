using Watermelon.Ipc.V1;

namespace Watermelon.CoreClient;

/// <summary>
/// Typed request builders.
///
/// Every operation is a request; the UI never constructs a frame by hand.
/// </summary>
public static class Requests
{
    public static Request Snapshot() => new()
    {
        SystemSnapshot = new SystemSnapshotRequest(),
    };

    public static Request Info() => new()
    {
        SystemInfo = new SystemInfoRequest(),
    };

    public static Request Shutdown(bool pauseActive) => new()
    {
        SystemShutdown = new SystemShutdownRequest { PauseActive = pauseActive },
    };

    public static Request Probe(string url, DownloadOptionsDto options) => new()
    {
        ProbeRun = new ProbeRunRequest { Url = url, Options = options },
    };

    public static Request Search(string query, uint limit, DownloadOptionsDto options) => new()
    {
        ProbeRun = new ProbeRunRequest
        {
            Search = new SearchSourceDto { Query = query, Limit = limit },
            Options = options,
        },
    };

    public static Request CreateJob(
        string requestId,
        string probeId,
        IEnumerable<uint> selection,
        string profileId,
        DownloadOptionsDto options,
        string title)
    {
        var request = new JobCreateRequest
        {
            RequestId = requestId,
            ProbeId = probeId,
            ProfileId = profileId,
            Options = options,
            Title = title,
        };
        request.Selection.AddRange(selection);
        return new Request { JobsCreate = request };
    }

    public static Request Jobs(uint limit) => new()
    {
        JobsList = new JobListRequest { Limit = limit },
    };

    public static Request Tasks(string jobId, uint offset, uint limit) => new()
    {
        TasksList = new TaskListRequest { JobId = jobId, Offset = offset, Limit = limit },
    };

    public static Request PauseJob(string jobId) => new() { JobsPause = new JobIdRequest { JobId = jobId } };

    public static Request ResumeJob(string jobId) => new() { JobsResume = new JobIdRequest { JobId = jobId } };

    public static Request CancelJob(string jobId) => new() { JobsCancel = new JobIdRequest { JobId = jobId } };

    public static Request RemoveJob(string jobId) => new() { JobsRemove = new JobIdRequest { JobId = jobId } };

    public static Request RetryFailed(string jobId) => new() { JobsRetryFailed = new JobIdRequest { JobId = jobId } };

    public static Request RetryTask(string taskId) => new() { TasksRetry = new TaskIdRequest { TaskId = taskId } };

    public static Request CancelTask(string taskId) => new() { TasksCancel = new TaskIdRequest { TaskId = taskId } };

    public static Request LibrarySearch(string query, uint offset, uint limit) => new()
    {
        LibrarySearch = new LibrarySearchRequest { Query = query, Offset = offset, Limit = limit },
    };

    public static Request LibraryRecent(uint limit) => new()
    {
        LibraryRecent = new LibraryRecentRequest { Limit = limit },
    };

    public static Request LibraryOpen(string entryId) => new()
    {
        LibraryOpen = new LibraryIdRequest { EntryId = entryId },
    };

    public static Request LibraryReveal(string entryId) => new()
    {
        LibraryReveal = new LibraryIdRequest { EntryId = entryId },
    };

    public static Request LibraryDelete(string entryId, bool deleteFiles) => new()
    {
        LibraryDelete = new LibraryIdRequest { EntryId = entryId, DeleteFiles = deleteFiles },
    };

    public static Request Settings() => new() { SettingsGet = new SettingsGetRequest() };

    public static Request UpdateSettings(
        SettingsDto settings,
        string proxyPassword,
        bool clearProxyPassword) => new()
    {
        SettingsUpdate = new SettingsUpdateRequest
        {
            Settings = settings,
            ProxyPassword = proxyPassword,
            ClearProxyPassword = clearProxyPassword,
        },
    };

    public static Request Cookies() => new() { CookiesList = new CookiesListRequest() };

    public static Request CollectCookies(string browser, string profile) => new()
    {
        CookiesCollect = new CookiesCollectRequest { Browser = browser, Profile = profile },
    };

    public static Request ImportCookies(string path) => new()
    {
        CookiesImport = new CookiesImportRequest { Path = path },
    };

    public static Request DeleteCookieJar(string jarId) => new()
    {
        CookiesDelete = new CookieJarIdRequest { JarId = jarId },
    };

    public static Request NetworkTest(NetworkProxyDto proxy, string password) => new()
    {
        NetworkTest = new NetworkTestRequest { Proxy = proxy, Password = password },
    };

    public static Request Profiles() => new() { ProfilesList = new ProfilesListRequest() };

    public static Request UpsertProfile(ProfileDto profile) => new()
    {
        ProfilesUpsert = new ProfileUpsertRequest { Profile = profile },
    };

    public static Request DeleteProfile(string profileId) => new()
    {
        ProfilesDelete = new ProfileIdRequest { ProfileId = profileId },
    };

    public static Request NamingPreview(NamingTemplatesDto templates, Dictionary<string, string> fields, uint index)
    {
        var request = new NamingPreviewRequest { Templates = templates, Index = index };
        foreach (var (key, value) in fields)
        {
            request.Fields[key] = value;
        }
        return new Request { NamingPreview = request };
    }

    public static Request Tools() => new() { ToolsList = new ToolsListRequest() };

    public static Request InstallTools(string manifestUrl) => new()
    {
        ToolsInstall = new ToolsInstallRequest { ManifestUrl = manifestUrl },
    };

    public static Request ActivateTools(string setId) => new()
    {
        ToolsActivate = new ToolsActivateRequest { SetId = setId },
    };

    public static Request RemoveTools(string setId) => new()
    {
        ToolsRemove = new ToolsRemoveRequest { SetId = setId },
    };

    public static Request CheckTools(string setId) => new()
    {
        ToolsCheck = new ToolsCheckRequest { SetId = setId },
    };

    public static Request Logs(uint lines) => new() { LogsTail = new LogsTailRequest { Lines = lines } };

    public static Request Diagnostics() => new() { DiagnosticsExport = new DiagnosticsExportRequest() };

    public static Request OutputRoots() => new() { OutputRootsList = new OutputRootsRequest() };

    public static Request AddOutputRoot(string path) => new()
    {
        OutputRootsAdd = new OutputRootAddRequest { Path = path },
    };

    public static Request UpdateCheck() => new() { UpdateCheck = new UpdateCheckRequest() };

    public static Request UpdateInstall(string version) => new()
    {
        UpdateInstall = new UpdateInstallRequest { Version = version },
    };
}
