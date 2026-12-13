using System.Threading;

namespace Watermelon.Desktop.Windows;

/// <summary>
/// Keeps a single desktop process per user session.
///
/// The process that creates the named mutex owns the instance. A later launch
/// opens the activation event, asks the owner to show its window and exits
/// without creating a second window or tray icon. The activation event is
/// created before the mutex, so a launch that observes the mutex can always
/// reach the owner even while the owner is still starting.
/// </summary>
public sealed class SingleInstance : IDisposable
{
    private const string MutexName = @"Local\Watermelon.Desktop.Instance";
    private const string ActivationName = @"Local\Watermelon.Desktop.Activate";

    private readonly Mutex _mutex;
    private readonly EventWaitHandle _activation;
    private readonly EventWaitHandle _stop;
    private readonly Thread _listener;

    /// <summary>The instance owned by this process, or null for a later launch.</summary>
    public static SingleInstance? Current { get; private set; }

    private SingleInstance(Mutex mutex, EventWaitHandle activation, EventWaitHandle stop)
    {
        _mutex = mutex;
        _activation = activation;
        _stop = stop;
        _listener = new Thread(Listen)
        {
            IsBackground = true,
            Name = "Watermelon activation",
        };
        _listener.Start();
    }

    /// <summary>Raised on a background thread when another launch asks for the window.</summary>
    public event Action? ActivationRequested;

    /// <summary>
    /// Claims the instance or asks the owner to show itself.
    ///
    /// Returns the guard for the first process and null for a later launch,
    /// which has already signalled the owner and must end immediately.
    /// </summary>
    public static SingleInstance? Acquire()
    {
        var activation = new EventWaitHandle(false, EventResetMode.AutoReset, ActivationName);
        var mutex = new Mutex(false, MutexName, out var created);
        if (!created)
        {
            activation.Set();
            activation.Dispose();
            mutex.Dispose();
            return null;
        }
        var stop = new EventWaitHandle(false, EventResetMode.AutoReset);
        Current = new SingleInstance(mutex, activation, stop);
        return Current;
    }

    private void Listen()
    {
        WaitHandle[] handles = { _activation, _stop };
        while (WaitHandle.WaitAny(handles) == 0)
        {
            ActivationRequested?.Invoke();
        }
    }

    public void Dispose()
    {
        Current = null;
        _stop.Set();
        if (_listener != Thread.CurrentThread)
        {
            _listener.Join();
        }
        _activation.Dispose();
        _stop.Dispose();
        _mutex.Dispose();
    }
}
