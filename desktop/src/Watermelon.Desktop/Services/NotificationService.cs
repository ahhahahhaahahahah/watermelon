using Avalonia.Controls;
using Watermelon.Desktop.Windows;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Windows notifications.
///
/// A toast is raised through the Windows notification API. When the registration
/// is unavailable the tray icon remains the only signal, which is documented
/// behavior rather than a silent failure.
/// </summary>
public sealed class NotificationService
{
    private readonly Window _owner;

    public NotificationService(Window owner)
    {
        _owner = owner;
    }

    public void Notify(string title, string message)
    {
        if (!WindowsIntegration.IsSupported)
        {
            return;
        }
        WindowsIntegration.ShowToast(title, message);
    }

    public Window Owner => _owner;
}
