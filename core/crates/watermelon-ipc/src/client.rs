//! IPC client used by the CLI and by integration tooling.
//!
//! One reader task owns the socket. Responses are routed to the waiting caller
//! by request id, events are broadcast to subscribers. When the socket closes,
//! every waiting caller is released with an error: a request must never wait
//! forever for a core that is already gone.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::net::windows::named_pipe::ClientOptions;
use tokio::sync::{broadcast, oneshot, Mutex};

use crate::framing::{read_frame, write_frame, FrameError};
use crate::proto::{frame, Event, Frame, Hello, Request, Response};
use crate::{PROTOCOL_MAJOR, PROTOCOL_MINOR};

type PendingResult = Result<Response, FrameError>;
type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<PendingResult>>>>;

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
                            let _ = waiting.send(Ok(response));
                        }
                    }
                    Some(frame::Kind::Event(event)) => {
                        let _ = event_sender.send(event);
                    }
                    _ => {}
                }
            }
            // The core is gone. A caller that is still waiting must observe a
            // failure instead of a request that never completes.
            let mut pending = reader_pending.lock().await;
            for (_, waiting) in pending.drain() {
                let _ = waiting.send(Err(FrameError::Closed));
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

        match receiver.await {
            Ok(result) => result,
            Err(_) => Err(FrameError::Closed),
        }
    }

    pub async fn shutdown(self) {
        {
            let mut pending = self.pending.lock().await;
            for (_, waiting) in pending.drain() {
                let _ = waiting.send(Err(FrameError::Closed));
            }
        }
        self.reader_task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ServerOptions;

    use crate::proto::HelloAck;

    fn pipe_name() -> String {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            r"\\.\pipe\watermelon-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        )
    }

    #[tokio::test]
    async fn a_waiting_call_fails_when_the_core_closes_the_pipe() {
        let name = pipe_name();
        // The pipe must exist before the client tries to open it, otherwise the
        // connect races the server and fails with a missing file.
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&name)
            .expect("test pipe");
        let server = tokio::spawn(async move {
            server.connect().await.expect("client connects");
            let (mut reader, mut writer) = tokio::io::split(server);
            let _ = read_frame(&mut reader).await.expect("hello");
            let ack = Frame {
                request_id: 0,
                kind: Some(frame::Kind::HelloAck(HelloAck {
                    protocol_major: PROTOCOL_MAJOR,
                    protocol_minor: PROTOCOL_MINOR,
                    core_version: "test".to_string(),
                    resync_required: false,
                })),
            };
            write_frame(&mut writer, &ack).await.expect("ack");
            // Read the request, then close without answering it. The caller must
            // be released by the reader task instead of waiting forever.
            let _ = read_frame(&mut reader).await.expect("request");
        });

        let client = IpcClient::connect(&name).await.expect("connect");
        let result =
            tokio::time::timeout(Duration::from_secs(5), client.call(Request { kind: None }))
                .await
                .expect("the call must not wait forever");

        assert!(matches!(result, Err(FrameError::Closed)));
        client.shutdown().await;
        server.await.expect("server task");
    }
}
