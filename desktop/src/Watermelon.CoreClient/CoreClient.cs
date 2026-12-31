using System.Buffers.Binary;
using System.IO;
using System.IO.Pipes;
using Google.Protobuf;
using Watermelon.Ipc.V1;

namespace Watermelon.CoreClient;

/// <summary>
/// Connection to the Watermelon core over a named pipe.
///
/// One reader task owns the socket. Responses are routed to the waiting caller
/// by request id, events are raised on the caller's synchronization context.
/// When the pipe closes, every waiting caller is released with an error: a
/// request must never wait forever for a core that is already gone.
/// </summary>
public sealed class CoreConnection : IAsyncDisposable
{
    private const uint ProtocolMajor = 1;
    private const uint ProtocolMinor = 5;
    private const int MaxFrameBytes = 64 * 1024 * 1024;

    private readonly NamedPipeClientStream _pipe;
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private readonly Dictionary<ulong, TaskCompletionSource<Response>> _pending = new();
    private readonly object _pendingLock = new();
    private readonly CancellationTokenSource _shutdown = new();
    private ulong _nextRequest;
    private Task? _reader;
    private bool _disposed;
    private int _closed;

    private CoreConnection(NamedPipeClientStream pipe)
    {
        _pipe = pipe;
    }

    /// <summary>Raised for every event pushed by the core.</summary>
    public event Action<Event>? EventReceived;

    /// <summary>Raised once when the connection is closed by the core.</summary>
    public event Action<string>? Disconnected;

    /// <summary>Opens a connection and performs the protocol handshake.</summary>
    public static async Task<CoreConnection> ConnectAsync(string pipeName, CancellationToken cancellationToken)
    {
        var pipe = new NamedPipeClientStream(".", pipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
        try
        {
            await pipe.ConnectAsync(1000, cancellationToken).ConfigureAwait(false);
            var client = new CoreConnection(pipe);

            var hello = new Frame
            {
                RequestId = 0,
                Hello = new Hello
                {
                    ProtocolMajor = ProtocolMajor,
                    ProtocolMinor = ProtocolMinor,
                    ClientName = "watermelon-desktop",
                    LastEventSeq = 0,
                },
            };
            await client.WriteFrameAsync(hello, cancellationToken).ConfigureAwait(false);
            var ack = await client.ReadFrameAsync(cancellationToken).ConfigureAwait(false);
            if (ack.KindCase != Frame.KindOneofCase.HelloAck)
            {
                throw new InvalidOperationException("core did not acknowledge the handshake");
            }
            if (ack.HelloAck.ProtocolMajor != ProtocolMajor)
            {
                throw new InvalidOperationException(
                    $"incompatible protocol major {ack.HelloAck.ProtocolMajor}");
            }

            // The reader lifetime is controlled by the client shutdown token, not by
            // the connection cancellation token, so the token is intentionally not
            // propagated here.
            client._reader = Task.Run(
                () => client.ReadLoopAsync(client._shutdown.Token),
                CancellationToken.None);
            return client;
        }
        catch
        {
            await pipe.DisposeAsync().ConfigureAwait(false);
            throw;
        }
    }

    /// <summary>Sends a request and waits for the matching response.</summary>
    public async Task<Response> CallAsync(Request request, CancellationToken cancellationToken)
    {
        var requestId = Interlocked.Increment(ref _nextRequest);
        var completion = new TaskCompletionSource<Response>(TaskCreationOptions.RunContinuationsAsynchronously);
        lock (_pendingLock)
        {
            _pending[requestId] = completion;
        }

        try
        {
            var frame = new Frame { RequestId = requestId, Request = request };
            await WriteFrameAsync(frame, cancellationToken).ConfigureAwait(false);
            return await completion.Task.WaitAsync(cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            lock (_pendingLock)
            {
                _pending.Remove(requestId);
            }
        }
    }

    private async Task ReadLoopAsync(CancellationToken cancellationToken)
    {
        try
        {
            while (!cancellationToken.IsCancellationRequested)
            {
                var frame = await ReadFrameAsync(cancellationToken).ConfigureAwait(false);
                switch (frame.KindCase)
                {
                    case Frame.KindOneofCase.Response:
                        TaskCompletionSource<Response>? completion = null;
                        lock (_pendingLock)
                        {
                            if (_pending.Remove(frame.RequestId, out var pending))
                            {
                                completion = pending;
                            }
                        }
                        completion?.TrySetResult(frame.Response);
                        break;
                    case Frame.KindOneofCase.Event:
                        EventReceived?.Invoke(frame.Event);
                        break;
                }
            }
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception error)
        {
            NotifyDisconnected(error.Message);
        }
        finally
        {
            FailPending();
            NotifyDisconnected("the core connection is closed");
        }
    }

    /// <summary>
    /// Releases every caller that is still waiting for a response.
    ///
    /// Without this step a request sent just before the pipe closed would wait
    /// for a response that can never arrive, and the window would keep the
    /// action disabled forever.
    /// </summary>
    private void FailPending()
    {
        List<TaskCompletionSource<Response>> waiting;
        lock (_pendingLock)
        {
            waiting = _pending.Values.ToList();
            _pending.Clear();
        }
        foreach (var completion in waiting)
        {
            completion.TrySetException(new IOException("the core connection is closed"));
        }
    }

    private void NotifyDisconnected(string reason)
    {
        if (Interlocked.Exchange(ref _closed, 1) != 0)
        {
            return;
        }
        Disconnected?.Invoke(reason);
    }

    private async Task<Frame> ReadFrameAsync(CancellationToken cancellationToken)
    {
        var header = new byte[4];
        await _pipe.ReadExactlyAsync(header, cancellationToken).ConfigureAwait(false);
        var length = BinaryPrimitives.ReadUInt32LittleEndian(header);
        if (length == 0 || length > MaxFrameBytes)
        {
            throw new InvalidOperationException($"invalid frame length {length}");
        }
        var payload = new byte[length];
        await _pipe.ReadExactlyAsync(payload, cancellationToken).ConfigureAwait(false);
        return Frame.Parser.ParseFrom(payload);
    }

    private async Task WriteFrameAsync(Frame frame, CancellationToken cancellationToken)
    {
        var payload = frame.ToByteArray();
        var header = new byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(header, (uint)payload.Length);
        await _writeLock.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            await _pipe.WriteAsync(header, cancellationToken).ConfigureAwait(false);
            await _pipe.WriteAsync(payload, cancellationToken).ConfigureAwait(false);
            await _pipe.FlushAsync(cancellationToken).ConfigureAwait(false);
        }
        finally
        {
            _writeLock.Release();
        }
    }

    /// <summary>
    /// Closes the pipe once.
    ///
    /// A connection can be released by a shutdown request and again by its
    /// owner, so disposal is idempotent: the second call does nothing instead of
    /// touching a disposed token source.
    /// </summary>
    public async ValueTask DisposeAsync()
    {
        if (_disposed)
        {
            return;
        }
        _disposed = true;
        _shutdown.Cancel();
        // Closing the pipe releases a pending read on Windows even when the
        // cancellation token alone cannot interrupt the overlapped operation.
        // Awaiting the reader first could deadlock the application on exit.
        try
        {
            await _pipe.DisposeAsync().ConfigureAwait(false);
        }
        catch (Exception)
        {
        }
        if (_reader is not null)
        {
            try
            {
                await _reader.ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
            }
            catch (Exception)
            {
            }
        }
        _shutdown.Dispose();
        _writeLock.Dispose();
    }
}
