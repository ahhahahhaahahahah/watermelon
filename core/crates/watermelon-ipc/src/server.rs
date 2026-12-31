//! Named pipe server.
//!
//! Every client gets a task. A client that cannot keep up loses progress events
//! first and is disconnected on overflow, then reconnects with a snapshot.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::{broadcast, Mutex};
use tokio_util::sync::CancellationToken;

use crate::framing::{read_frame, write_frame, FrameError};
use crate::proto::{event, frame, request, response, Event, Frame, HelloAck, Request, Response};
use crate::{PROTOCOL_MAJOR, PROTOCOL_MINOR};

const EVENT_BUFFER: usize = 4096;

#[async_trait]
pub trait RequestHandler: Send + Sync {
    async fn handle(&self, request: Request) -> Response;
    async fn snapshot(&self) -> Response;
}

pub struct CoreEventBus {
    sender: broadcast::Sender<Event>,
    sequence: AtomicU64,
}

impl CoreEventBus {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(EVENT_BUFFER);
        Self {
            sender,
            sequence: AtomicU64::new(1),
        }
    }

    pub fn publish(&self, mut event: Event) -> u64 {
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst);
        event.seq = sequence;
        let _ = self.sender.send(event);
        sequence
    }

    pub fn current_sequence(&self) -> u64 {
        self.sequence.load(Ordering::SeqCst)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.sender.subscribe()
    }
}

impl Default for CoreEventBus {
    fn default() -> Self {
        Self::new()
    }
}

/// Counts live IPC clients.
///
/// The transport owns the count because it is the only place that knows when a
/// pipe is accepted and when its task ends. The daemon uses the count to stop
/// itself when nothing is connected and no work is running, so a desktop that
/// crashes or is killed never leaves an orphan core holding the database.
#[derive(Debug, Default)]
pub struct ConnectionRegistry {
    clients: AtomicUsize,
}

impl ConnectionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a client that connected.
    pub fn enter(&self) {
        self.clients.fetch_add(1, Ordering::SeqCst);
    }

    /// Records a client that disconnected.
    ///
    /// The count saturates at zero: a double disconnect must not wrap the
    /// counter into a huge value and hide a real client.
    pub fn leave(&self) {
        let mut current = self.clients.load(Ordering::SeqCst);
        while current > 0 {
            match self.clients.compare_exchange(
                current,
                current - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return,
                Err(value) => current = value,
            }
        }
    }

    pub fn count(&self) -> usize {
        self.clients.load(Ordering::SeqCst)
    }
}

pub struct IpcServer {
    pipe_name: String,
    handler: Arc<dyn RequestHandler>,
    bus: Arc<CoreEventBus>,
    connections: Arc<ConnectionRegistry>,
    observer: ConnectionObserver,
}

/// Notified when a client connects or disconnects. The transport does not know
/// how the host logs or meters connections.
pub type ConnectionObserver = Arc<dyn Fn(bool) + Send + Sync>;

/// Owns the connection count for one client task.
///
/// A guard releases the count and the observer on every exit path, including a
/// panic in the request handler. Without it a panicking task would leave the
/// counter above zero and the idle watchdog would never stop the core.
struct ConnectionGuard {
    connections: Arc<ConnectionRegistry>,
    observer: ConnectionObserver,
}

impl ConnectionGuard {
    fn new(connections: Arc<ConnectionRegistry>, observer: ConnectionObserver) -> Self {
        connections.enter();
        observer(true);
        Self {
            connections,
            observer,
        }
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        (self.observer)(false);
        self.connections.leave();
    }
}

impl IpcServer {
    pub fn new(
        pipe_name: String,
        handler: Arc<dyn RequestHandler>,
        bus: Arc<CoreEventBus>,
        connections: Arc<ConnectionRegistry>,
        observer: ConnectionObserver,
    ) -> Self {
        Self {
            pipe_name,
            handler,
            bus,
            connections,
            observer,
        }
    }

    /// Runs the accept loop until cancellation.
    pub async fn run(&self, cancel: CancellationToken) -> std::io::Result<()> {
        let mut server = ServerOptions::new()
            .first_pipe_instance(false)
            .create(&self.pipe_name)?;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                result = server.connect() => {
                    if let Err(error) = result {
                        if cancel.is_cancelled() {
                            break;
                        }
                        return Err(error);
                    }
                    let connected = server;
                    server = ServerOptions::new()
                        .first_pipe_instance(false)
                        .create(&self.pipe_name)?;
                    let handler = self.handler.clone();
                    let bus = self.bus.clone();
                    let connections = self.connections.clone();
                    let observer = self.observer.clone();
                    tokio::spawn(async move {
                        // The count is raised before the observer runs, so a
                        // watcher that reacts to the connection never sees a
                        // client that is already gone. The guard releases it on
                        // every exit path.
                        let _guard = ConnectionGuard::new(connections, observer);
                        let _ = serve_client(connected, handler, bus).await;
                    });
                }
            }
        }

        Ok(())
    }
}

async fn serve_client(
    pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    handler: Arc<dyn RequestHandler>,
    bus: Arc<CoreEventBus>,
) -> Result<(), FrameError> {
    let (mut reader, writer) = tokio::io::split(pipe);
    let writer = Arc::new(Mutex::new(writer));

    let hello = read_frame(&mut reader).await?;
    let Some(frame::Kind::Hello(hello)) = hello.kind else {
        return Err(FrameError::Decode("expected hello".to_string()));
    };
    if hello.protocol_major != PROTOCOL_MAJOR {
        let ack = Frame {
            request_id: 0,
            kind: Some(frame::Kind::HelloAck(HelloAck {
                protocol_major: PROTOCOL_MAJOR,
                protocol_minor: PROTOCOL_MINOR,
                core_version: env!("CARGO_PKG_VERSION").to_string(),
                resync_required: true,
            })),
        };
        let mut guard = writer.lock().await;
        write_frame(&mut *guard, &ack).await?;
        return Ok(());
    }

    let mut events = bus.subscribe();
    let resync_required = hello.last_event_seq.saturating_add(1) < bus.current_sequence();
    let ack = Frame {
        request_id: 0,
        kind: Some(frame::Kind::HelloAck(HelloAck {
            protocol_major: PROTOCOL_MAJOR,
            protocol_minor: PROTOCOL_MINOR,
            core_version: env!("CARGO_PKG_VERSION").to_string(),
            resync_required,
        })),
    };
    {
        let mut guard = writer.lock().await;
        write_frame(&mut *guard, &ack).await?;
    }

    let event_writer = writer.clone();
    let event_task = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let frame = Frame {
                        request_id: 0,
                        kind: Some(frame::Kind::Event(event)),
                    };
                    let mut guard = event_writer.lock().await;
                    if write_frame(&mut *guard, &frame).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let frame = Frame {
                        request_id: 0,
                        kind: Some(frame::Kind::Event(Event {
                            seq: 0,
                            kind: Some(event::Kind::Warning(crate::proto::WarningEvent {
                                code: "core.resync_required".to_string(),
                                message: "the client fell behind and must request a snapshot"
                                    .to_string(),
                            })),
                        })),
                    };
                    let mut guard = event_writer.lock().await;
                    if write_frame(&mut *guard, &frame).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let result = loop {
        match read_frame(&mut reader).await {
            Ok(frame) => {
                let request_id = frame.request_id;
                match frame.kind {
                    Some(frame::Kind::Request(request)) => {
                        let response = dispatch(&handler, request).await;
                        let frame = Frame {
                            request_id,
                            kind: Some(frame::Kind::Response(response)),
                        };
                        let mut guard = writer.lock().await;
                        if write_frame(&mut *guard, &frame).await.is_err() {
                            break Ok(());
                        }
                    }
                    Some(frame::Kind::Cancel(_)) => {}
                    Some(frame::Kind::Hello(_)) => {}
                    _ => {}
                }
            }
            Err(FrameError::Closed) => break Ok(()),
            Err(error) => break Err(error),
        }
    };

    event_task.abort();
    result
}

async fn dispatch(handler: &Arc<dyn RequestHandler>, request: Request) -> Response {
    match request.kind {
        Some(request::Kind::SystemSnapshot(_)) => handler.snapshot().await,
        _ => handler.handle(request).await,
    }
}

/// Builds an empty response.
pub fn empty_response() -> Response {
    Response {
        kind: Some(response::Kind::Empty(crate::proto::EmptyResponse {})),
    }
}

/// Builds an error response.
pub fn error_response(code: &str, message: &str, trace_id: &str) -> Response {
    Response {
        kind: Some(response::Kind::Error(crate::proto::ErrorDto {
            code: code.to_string(),
            message: message.to_string(),
            trace_id: trace_id.to_string(),
            parameters: Vec::new(),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_count_saturates_at_zero() {
        let registry = ConnectionRegistry::new();
        registry.enter();
        registry.enter();
        assert_eq!(registry.count(), 2);
        registry.leave();
        registry.leave();
        registry.leave();
        assert_eq!(registry.count(), 0);
    }

    #[test]
    fn the_event_bus_assigns_a_monotonic_sequence() {
        let bus = CoreEventBus::new();
        let first = bus.publish(Event { seq: 0, kind: None });
        let second = bus.publish(Event { seq: 0, kind: None });
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        // `current_sequence` is the next number to assign, not the last one.
        // A client that saw sequence 2 compares `2 + 1 < 3` and does not resync.
        assert_eq!(bus.current_sequence(), 3);
    }
}
