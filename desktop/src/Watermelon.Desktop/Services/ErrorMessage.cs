using Watermelon.CoreClient;
using Watermelon.Desktop.Localization;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Translates failures into a sentence the user can act on.
///
/// The core and the engine report stable codes, never display text: a code is
/// the contract, the sentence is presentation. Raw exception messages stay in
/// the log, so a technical detail can never reach the window as an untranslated
/// block of English.
/// </summary>
public static class ErrorMessage
{
    /// <summary>Describes an exception raised by a request or a connection.</summary>
    public static string Describe(Exception error)
    {
        return error switch
        {
            CoreRequestException request => ForCode(request.Code, request.Message),
            OperationCanceledException => Localizer.Instance["error.request.failed"],
            TimeoutException => Localizer.Instance["error.request.failed"],
            _ => ForMessage(error.Message),
        };
    }

    /// <summary>Describes a stable code reported by the core, the engine or an update.</summary>
    public static string ForCode(string? code, string? detail = null)
    {
        var specific = ForDetail(code, detail);
        if (specific is not null)
        {
            return specific;
        }
        var key = code switch
        {
            null or "" => "error.request.failed",
            "protocol.empty_request" or "request.empty_payload" or "request.invalid_source"
                or "request.invalid_id" or "probe.not_found" => "error.request.invalid",
            "job.not_found" => "error.job.not_found",
            "store.error" => "error.store",
            "scheduler.unavailable" => "error.scheduler",
            "toolchain.not_ready" or "toolchain.not_found" or "engine.not_available" => "error.tools.missing",
            "toolchain.install" or "toolchain.activate_failed" or "toolchain.check_failed"
                or "toolchain.manifest_invalid" or "toolchain.remove_failed"
                or "toolchain.unavailable" or "toolchain.active" or "toolchain.store" => "error.tools.install",
            "settings.proxy" or "settings.network" => "error.proxy.test",
            "settings.cookies" => "error.cookies.write",
            "settings.invalid" or "domain.invalid_option" => "error.settings.invalid",
            "domain.invalid_source_url" => "error.source.invalid",
            "domain.invalid_template" or "domain.unsafe_path" or "domain.invalid_transition"
                or "capability.missing" => "error.request.invalid",
            "cookies.collect_failed" or "cookies.invalid_browser" => "error.cookies.browser",
            "cookies.import_failed" => "error.cookies.import",
            "cookies.delete_failed" => "error.cookies.delete",
            "cookies.invalid_path" or "cookies.read" => "error.cookies.read",
            "cookies.unsupported" => "error.cookies.unsupported",
            "cookies.missing" => "error.cookies.missing",
            "cookies.invalid" => "error.cookies.file",
            "cookies.empty" => "error.cookies.empty",
            "cookies.utf8" => "error.cookies.utf8",
            "output_root.missing" or "library.root_missing" => "error.output.missing",
            "output_root.invalid" => "error.output.invalid",
            "library.not_found" => "error.library.missing",
            "library.file_missing" => "error.file.missing",
            "library.no_artifact" or "shell.failed" or "shell.outside_root" => "error.file.missing",
            "logs.open_failed" => "error.logs.open",
            "logs.error" => "error.request.failed",
            "updates.manifest_fetch" or "updates.signature_fetch" or "updates.check"
                or "updates.manifest" => "error.updates.check",
            "updates.signature" => "error.updates.signature",
            "updates.download" => "error.updates.download",
            "updates.digest" => "error.updates.digest",
            "updates.format" => "error.updates.format",
            "updates.restart" or "updates.version_changed" => "error.updates.restart",
            "updates.storage" => "error.updates.storage",
            "engine.network" => "error.engine.network",
            "engine.authentication" => "error.engine.authentication",
            "engine.cookies" => "error.engine.cookies",
            "engine.rate_limited" => "error.engine.rate_limited",
            "engine.unavailable" => "error.engine.unavailable",
            "engine.geo_blocked" => "error.engine.geo_blocked",
            "engine.live_unsupported" => "error.engine.live_unsupported",
            "engine.disk_full" => "error.engine.disk_full",
            "engine.path_invalid" => "error.engine.path_invalid",
            "engine.postprocessing" => "error.engine.postprocessing",
            "engine.process_missing" => "error.engine.process_missing",
            "engine.unsupported_url" => "error.engine.unsupported_url",
            "engine.formats_unavailable" => "error.engine.formats_unavailable",
            "engine.canceled" => "error.engine.canceled",
            "engine.unregistered" => "error.tools.install",
            "engine.unknown" or "job.failed" or "finalize.failed" => "error.engine.unknown",
            "core.interrupted" => "error.request.failed",
            _ => "error.request.failed",
        };
        return Localizer.Instance[key];
    }

    /// <summary>
    /// Refines a stable code with the diagnostic detail.
    ///
    /// A validation failure names the field, and an import failure names the
    /// broken line. The user needs the field or the reason, not the field path.
    /// </summary>
    private static string? ForDetail(string? code, string? detail)
    {
        if (string.IsNullOrEmpty(detail))
        {
            return null;
        }
        var text = detail.ToLowerInvariant();
        if (code is "settings.proxy" or "settings.network" or "domain.invalid_option")
        {
            if (text.Contains("network.proxy.host"))
            {
                return text.Contains("must not be empty")
                    ? Localizer.Instance["error.proxy.host"]
                    : Localizer.Instance["error.proxy.host_invalid"];
            }
            if (text.Contains("network.proxy.port"))
            {
                return Localizer.Instance["error.proxy.port"];
            }
            if (text.Contains("network.proxy.username"))
            {
                return Localizer.Instance["error.proxy.username"];
            }
            if (text.Contains("network.proxy.password"))
            {
                return Localizer.Instance["error.proxy.password"];
            }
            if (text.Contains("network.proxy.bypass"))
            {
                return Localizer.Instance["error.proxy.bypass"];
            }
        }
        if (code is "cookies.import_failed" or "cookies.invalid" or "cookies.read")
        {
            if (text.Contains("utf-8") || text.Contains("utf8"))
            {
                return Localizer.Instance["error.cookies.utf8"];
            }
            if (text.Contains("no cookies"))
            {
                return Localizer.Instance["error.cookies.empty"];
            }
            if (text.Contains("line") || text.Contains("seven"))
            {
                return Localizer.Instance["error.cookies.file"];
            }
            if (text.Contains("read") || text.Contains("open"))
            {
                return Localizer.Instance["error.cookies.read"];
            }
        }
        return null;
    }

    /// <summary>
    /// Describes a transport failure that never reached the core.
    ///
    /// Connection errors come from the host, not from a request, so they are
    /// recognized by their fixed phrases rather than by a code.
    /// </summary>
    private static string ForMessage(string message)
    {
        if (message.Contains("core is not connected", StringComparison.OrdinalIgnoreCase)
            || message.Contains("the core connection is closed", StringComparison.OrdinalIgnoreCase)
            || message.Contains("core connection is closed", StringComparison.OrdinalIgnoreCase)
            || message.Contains("core is shutting down", StringComparison.OrdinalIgnoreCase)
            || message.Contains("incompatible protocol", StringComparison.OrdinalIgnoreCase)
            || message.Contains("cannot connect to the core", StringComparison.OrdinalIgnoreCase))
        {
            return Localizer.Instance["error.core.disconnected"];
        }
        if (message.Contains("core did not start", StringComparison.OrdinalIgnoreCase)
            || message.Contains("watermelon-daemon.exe is missing", StringComparison.OrdinalIgnoreCase))
        {
            return Localizer.Instance["error.core.start"];
        }
        return Localizer.Instance["error.request.failed"];
    }
}
