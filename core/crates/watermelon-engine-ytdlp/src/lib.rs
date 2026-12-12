//! yt-dlp engine adapter.
//!
//! The adapter owns everything yt-dlp specific: argument construction, progress
//! parsing, probe parsing and error classification. The rest of the system sees
//! only the engine contract.

mod adapter;
mod args;
mod cookies;
mod error_map;
mod probe;
mod progress;

pub use adapter::YtDlpEngine;
