//! IPC client used by the CLI and by integration tooling.
//!
//! One reader task owns the socket. Responses are routed to the waiting caller
//! by request id, events are broadcast to subscribers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::net::windows::named_pipe::ClientOptions;
use tokio::sync::{broadcast, oneshot, Mutex};

use crate::framing::{read_frame, write_frame, FrameError};
use crate::proto::{frame, Event, Frame, Hello, Request, Response};
use crate::{PROTOCOL_MAJOR, PROTOCOL_MINOR};

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Response>>>>;

pub struct IpcClient {
    writer: Arc<Mutex<tokio::io::WriteHalf<tokio::net::windows::named_pipe::NamedPipeClient>>>,
    pending: PendingMap,
    events: broadcast::Sender<Event>,
    next_request: AtomicU64,
    reader_task: tokio::task::JoinHandle<()>,
}

impl IpcClient {
    pub async fn connect(pipe_name: &str) -> Result<Self, FrameError> {
        let client = ClientOptions::new()
            .open(pipe_name)
            .map_err(|error| FrameError::Io(error.to_string()))?;
        let (mut reader, writer) = tokio::io::split(client);
        let writer = Arc::new(Mutex::new(writer));

        let hello = Frame {
            request_id: 0,
            kind: Some(frame::Kind::Hello(Hello {
                protocol_major: PROTOCOL_MAJOR,
                protocol_minor: PROTOCOL_MINOR,
                client_name: "watermelon-client".to_string(),
                last_event_seq: 0,
            })),
        };
        {
            let mut guard = writer.lock().await;
            write_frame(&mut *guard, &hello).await?;
        }

        let ack = read_frame(&mut reader).await?;
        match ack.kind {
            Some(frame::Kind::HelloAck(ack)) => {
                if ack.protocol_major != PROTOCOL_MAJOR {
                    return Err(FrameError::Decode(format!(
                        "incompatible protocol major {}",
                        ack.protocol_major
                    )));
                }
            }
            _ => return Err(FrameError::Decode("expected hello ack".to_string())),
        }

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = pending.clone();
        let (sender, _) = broadcast::channel(4096);
        let event_sender = sender.clone();

        let reader_task = tokio::spawn(async move {
            while let Ok(frame) = read_frame(&mut reader).await {
                match frame.kind {
                    Some(frame::Kind::Response(response)) => {
                        let waiting = reader_pending.lock().await.remove(&frame.request_id);
                        if let Some(waiting) = waiting {
                            let _ = waiting.send(response);
                        }
                    }
                    Some(frame::Kind::Event(event)) => {
                        let _ = event_sender.send(event);
                    }
                    _ => {}
                }
            }
        });

        Ok(Self {
            writer,
            pending,
            events: sender,
            next_request: AtomicU64::new(1),
            reader_task,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Sends a request and waits for the matching response.
    pub async fn call(&self, request: Request) -> Result<Response, FrameError> {
        let request_id = self.next_request.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().await.insert(request_id, sender);

        let frame = Frame {
            request_id,
            kind: Some(frame::Kind::Request(request)),
        };
        {
            let mut guard = self.writer.lock().await;
            if let Err(error) = write_frame(&mut *guard, &frame).await {
                self.pending.lock().await.remove(&request_id);
                return Err(error);
            }
        }

        receiver.await.map_err(|_| FrameError::Closed)
    }

    pub async fn shutdown(self) {
        self.reader_task.abort();
    }
}
