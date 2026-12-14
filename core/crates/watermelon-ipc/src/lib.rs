//! Typed IPC transport.
//!
//! Protobuf frames over a Windows named pipe. One frame is a 4 byte
//! little-endian length followed by the encoded message. The contract lives in
//! `protocol/watermelon/ipc/v1/watermelon.proto` and is generated for Rust and
//! C# from that single file.

pub mod client;
pub mod framing;
pub mod pipe;
pub mod server;

pub mod proto {
    #![allow(clippy::large_enum_variant)]
    include!(concat!(env!("OUT_DIR"), "/watermelon.v1.rs"));
}

pub use framing::{read_frame, write_frame, FrameError, MAX_FRAME_BYTES};
pub use pipe::pipe_name;
pub use server::{ConnectionObserver, ConnectionRegistry, CoreEventBus, IpcServer, RequestHandler};

/// Protocol version the core speaks.
///
/// A client negotiates the major version and uses the minor version to know
/// which optional additions the core supports.
pub const PROTOCOL_MAJOR: u32 = 1;
pub const PROTOCOL_MINOR: u32 = 5;

/// Human readable protocol version reported by diagnostics and the CLI.
pub const PROTOCOL_VERSION: &str = "1.5";
