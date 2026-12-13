using System.Runtime.InteropServices;
using Microsoft.Win32;
using Windows.Data.Xml.Dom;
using Windows.UI.Notifications;

namespace Watermelon.Desktop.Windows;

/// <summary>
/// Windows shell integration: backdrop, dark title bar, toasts and autostart.
///
/// The application supports Windows 10 1809 and newer. Toasts and the process
/// AUMID exist since 1809; the system backdrop attribute exists since Windows 11
/// 22H2, so it is applied when the build supports it and the Fluent background
/// is kept otherwise. The dark title bar uses a different DWM attribute before
/// Windows 10 2004.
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

    /// <summary>Shows a toast. Failure is not fatal: the tray icon remains.</summary>
    public static void ShowToast(string title, string message)
    {
        if (!IsSupported)
        {
            return;
        }
        Initialize();
        try
        {
            var content = new XmlDocument();
            content.LoadXml($"""
                <toast>
                  <visual>
                    <binding template="ToastGeneric">
                      <text>{Escape(title)}</text>
                      <text>{Escape(message)}</text>
                    </binding>
                  </visual>
                </toast>
                """);
            var notification = new ToastNotification(content);
            ToastNotificationManager.CreateToastNotifier(AppUserModelId).Show(notification);
        }
        catch (Exception)
        {
            // Notifications depend on a registered shortcut. The core keeps
            // running and the tray icon still communicates state.
        }
    }

    private static string Escape(string value)
    {
        return value
            .Replace("&", "&amp;", StringComparison.Ordinal)
            .Replace("<", "&lt;", StringComparison.Ordinal)
            .Replace(">", "&gt;", StringComparison.Ordinal);
    }

    /// <summary>
    /// Enables or disables starting the desktop application with the user
    /// session. The command points at the application executable, never at the
    /// daemon: the application owns the sidecar lifecycle.
    /// </summary>
    public static void SetAutostart(bool enabled)
    {
        var executable = Environment.ProcessPath;
        if (string.IsNullOrEmpty(executable))
        {
            return;
        }
        using var key = Registry.CurrentUser.OpenSubKey(
            @"Software\Microsoft\Windows\CurrentVersion\Run",
            writable: true);
        if (key is null)
        {
            return;
        }
        if (enabled)
        {
            key.SetValue("Watermelon", $"\"{executable}\" --minimized");
        }
        else
        {
            key.DeleteValue("Watermelon", throwOnMissingValue: false);
        }
    }

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(
        IntPtr hwnd,
        int attribute,
        ref int value,
        int size);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SetCurrentProcessExplicitAppUserModelID(string appId);
}
