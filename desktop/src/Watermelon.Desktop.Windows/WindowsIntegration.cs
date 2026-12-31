using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace Watermelon.Desktop.Windows;

/// <summary>
/// Windows shell integration: backdrop, dark title bar and autostart.
///
/// The application supports Windows 10 1809 and newer. The system backdrop
/// attribute exists since Windows 11 22H2, so it is applied when the build
/// supports it and the Fluent background is kept otherwise. The dark title bar
/// uses a different DWM attribute before Windows 10 2004.
/// </summary>
public static class WindowsIntegration
{
    private const int DwmwaUseImmersiveDarkModeEarly = 19;
    private const int DwmwaUseImmersiveDarkMode = 20;
    private const int DwmwaSystemBackdropType = 38;
    private const int BackdropMica = 2;
    private const string AppUserModelId = "Watermelon.Desktop";

    private static bool _initialized;

    /// <summary>True when the shell features are available on this build.</summary>
    public static bool IsSupported =>
        OperatingSystem.IsWindowsVersionAtLeast(10, 0, 17763);

    /// <summary>True when the system backdrop attribute exists on this build.</summary>
    public static bool SupportsMica =>
        OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22621);

    /// <summary>Registers the process AUMID used by toast notifications.</summary>
    public static void Initialize()
    {
        if (_initialized || !IsSupported)
        {
            return;
        }
        _initialized = true;
        _ = SetCurrentProcessExplicitAppUserModelID(AppUserModelId);
    }

    /// <summary>Applies the backdrop when available and a themed title bar.</summary>
    public static void EnableMica(IntPtr window, bool dark)
    {
        if (!IsSupported || window == IntPtr.Zero)
        {
            return;
        }
        if (SupportsMica)
        {
            var backdrop = BackdropMica;
            _ = DwmSetWindowAttribute(
                window,
                DwmwaSystemBackdropType,
                ref backdrop,
                sizeof(int));
        }
        var attribute = OperatingSystem.IsWindowsVersionAtLeast(10, 0, 19041)
            ? DwmwaUseImmersiveDarkMode
            : DwmwaUseImmersiveDarkModeEarly;
        var darkValue = dark ? 1 : 0;
        _ = DwmSetWindowAttribute(window, attribute, ref darkValue, sizeof(int));
    }

    /// <summary>
    /// Enables or disables starting the desktop application with the user
    /// session. The command points at the application executable, never at the
    /// daemon: the application owns the sidecar lifecycle.
    ///
    /// Returns false when the registry cannot be changed, so the caller can
    /// report the failure instead of crashing the window.
    /// </summary>
    public static bool SetAutostart(bool enabled)
    {
        var executable = Environment.ProcessPath;
        if (string.IsNullOrEmpty(executable))
        {
            return false;
        }
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(
                @"Software\Microsoft\Windows\CurrentVersion\Run",
                writable: true);
            if (key is null)
            {
                return false;
            }
            if (enabled)
            {
                key.SetValue("Watermelon", $"\"{executable}\"");
            }
            else
            {
                key.DeleteValue("Watermelon", throwOnMissingValue: false);
            }
            return true;
        }
        catch (Exception)
        {
            // A locked or denied registry hive is an environment failure, not
            // a reason to terminate the settings page.
            return false;
        }
    }

    /// <summary>
    /// Opens a folder in Explorer and brings the window to the foreground.
    ///
    /// The shell normally decides the z-order, and a folder opened by another
    /// process can land behind the application. The window handle of the new
    /// Explorer window is raised explicitly so the user sees the folder they
    /// asked for.
    /// </summary>
    public static void OpenFolder(string path)
    {
        if (!Directory.Exists(path))
        {
            Directory.CreateDirectory(path);
        }
        var before = new HashSet<IntPtr>(FindExplorerWindows());
        using var process = Process.Start(new ProcessStartInfo("explorer.exe", $"\"{path}\"")
        {
            UseShellExecute = true,
        });
        if (process is null)
        {
            return;
        }
        for (var attempt = 0; attempt < 40; attempt++)
        {
            Thread.Sleep(50);
            foreach (var handle in FindExplorerWindows())
            {
                if (before.Contains(handle))
                {
                    continue;
                }
                if (SetForegroundWindow(handle))
                {
                    return;
                }
            }
        }
    }

    /// <summary>Visible top-level Explorer windows.</summary>
    private static List<IntPtr> FindExplorerWindows()
    {
        var handles = new List<IntPtr>();
        EnumWindows(
            (handle, _) =>
            {
                if (!IsWindowVisible(handle))
                {
                    return true;
                }
                var threadId = GetWindowThreadProcessId(handle, out var processId);
                if (threadId == 0 || processId == 0)
                {
                    return true;
                }
                try
                {
                    using var process = Process.GetProcessById((int)processId);
                    if (string.Equals(process.ProcessName, "explorer", StringComparison.OrdinalIgnoreCase))
                    {
                        handles.Add(handle);
                    }
                }
                catch (ArgumentException)
                {
                    // The process ended between the enumeration and the lookup.
                }
                return true;
            },
            IntPtr.Zero);
        return handles;
    }

    private delegate bool EnumWindowsProc(IntPtr handle, IntPtr parameter);

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(
        IntPtr hwnd,
        int attribute,
        ref int value,
        int size);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SetCurrentProcessExplicitAppUserModelID(string appId);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr parameter);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsWindowVisible(IntPtr handle);

    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr handle, out uint processId);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(IntPtr handle);
}
