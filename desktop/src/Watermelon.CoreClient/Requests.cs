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

    public static Request SystemInfo() => new()
    {
        SystemInfo = new SystemInfoRequest(),
    };

    /// <summary>Stops the core; active jobs are paused before it exits.</summary>
    public static Request Shutdown(bool pauseActive) => new()
    {
        SystemShutdown = new SystemShutdownRequest { PauseActive = pauseActive },
    };

    public static Request Probe(string url, DownloadOptionsDto options) => new()
    {
        ProbeRun = new ProbeRunRequest { Url = url, Options = options },
    };

    public static Request QuickDownload(string requestId, string url) => new()
    {
        QuickDownload = new QuickDownloadRequest { RequestId = requestId, Url = url },
    };

    public static Request CancelProbe(string probeId) => new()
    {
        ProbeCancel = new ProbeCancelRequest { ProbeId = probeId },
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

    /// <summary>Newest tasks across every job, one card per task.</summary>
    public static Request RecentTasks(uint limit) => new()
    {
        TasksRecent = new TaskRecentRequest { Limit = limit },
    };

    public static Request PauseJob(string jobId) => new() { JobsPause = new JobIdRequest { JobId = jobId } };

    public static Request ResumeJob(string jobId) => new() { JobsResume = new JobIdRequest { JobId = jobId } };

    public static Request CancelJob(string jobId) => new() { JobsCancel = new JobIdRequest { JobId = jobId } };

    public static Request RemoveJob(string jobId) => new() { JobsRemove = new JobIdRequest { JobId = jobId } };

    public static Request RetryFailed(string jobId) => new() { JobsRetryFailed = new JobIdRequest { JobId = jobId } };

    public static Request PauseTask(string taskId) => new()
    {
        TasksPause = new TaskIdRequest { TaskId = taskId },
    };

    public static Request ResumeTask(string taskId) => new()
    {
        TasksResume = new TaskIdRequest { TaskId = taskId },
    };

    public static Request RemoveTask(string taskId) => new()
    {
        TasksRemove = new TaskIdRequest { TaskId = taskId },
    };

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

    public static Request OpenLibraryEntry(string entryId) => new()
    {
        LibraryOpen = new LibraryIdRequest { EntryId = entryId },
    };

    public static Request RevealLibraryEntry(string entryId) => new()
    {
        LibraryReveal = new LibraryIdRequest { EntryId = entryId },
    };

    public static Request GetLibraryEntry(string entryId) => new()
    {
        LibraryGet = new LibraryIdRequest { EntryId = entryId },
    };

    public static Request NetworkTest(NetworkProxyDto proxy, string password) => new()
    {
        NetworkTest = new NetworkTestRequest { Proxy = proxy, Password = password },
    };

    public static Request OutputRoot() => new() { OutputRootGet = new OutputRootGetRequest() };

    public static Request SetOutputRoot(string path) => new()
    {
        OutputRootSet = new OutputRootSetRequest { Path = path },
    };

    public static Request UpdateStatus() => new() { UpdateStatus = new UpdateStatusRequest() };

    /// <summary>Starts a check-and-install pass for the application and tools.</summary>
    public static Request RunUpdates() => new() { UpdatesRun = new UpdatesRunRequest() };

    /// <summary>Confirms that the new build loaded its data after an update.</summary>
    public static Request UpdateReady() => new() { UpdateReady = new UpdateReadyRequest() };
}
