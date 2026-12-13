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

    public static Request Settings() => new() { SettingsGet = new SettingsGetRequest() };

    /// <summary>Sends a partial settings update.</summary>
    public static Request SettingsPatch(
        SettingsPatch patch,
        string proxyPassword,
        bool clearProxyPassword) => new()
    {
        SettingsPatch = new SettingsPatchRequest
        {
            Patch = patch,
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

    public static Request Logs(uint lines) => new() { LogsTail = new LogsTailRequest { Lines = lines } };

    public static Request Diagnostics() => new() { DiagnosticsExport = new DiagnosticsExportRequest() };

    public static Request OutputRoots() => new() { OutputRootsList = new OutputRootsRequest() };

    public static Request AddOutputRoot(string path) => new()
    {
        OutputRootsAdd = new OutputRootAddRequest { Path = path },
    };
}
