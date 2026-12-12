//! Process execution port.
//!
//! Engines and toolchain installers never call the operating system directly.
//! The platform implementation owns tree termination, environment isolation and
//! line limits.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone)]
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Environment overrides. `None` removes a variable from the child.
    pub env: Vec<(String, Option<String>)>,
    pub stdin_null: bool,
}

impl ProcessSpec {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            stdin_null: true,
        }
    }

    pub fn arg(mut self, value: impl Into<String>) -> Self {
        self.args.push(value.into());
        self
    }

    pub fn args<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(values.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), Some(value.into())));
        self
    }

    pub fn env_remove(mut self, key: impl Into<String>) -> Self {
        self.env.push((key.into(), None));
        self
    }
}

#[derive(Debug, Clone)]
pub struct ProcessResult {
    pub exit_code: Option<i32>,
    pub canceled: bool,
}

#[derive(Debug, Clone)]
pub struct CapturedOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub canceled: bool,
}

pub type LineSink = Arc<dyn Fn(StreamKind, String) + Send + Sync>;

#[derive(Debug, Clone, Error)]
pub enum ProcessError {
    #[error("failed to start {program}: {message}")]
    Spawn { program: String, message: String },
    #[error("process io error: {0}")]
    Io(String),
    #[error("process canceled")]
    Canceled,
}

#[async_trait]
pub trait ProcessRunner: Send + Sync {
    async fn run_streaming(
        &self,
        spec: ProcessSpec,
        cancel: CancellationToken,
        sink: LineSink,
    ) -> Result<ProcessResult, ProcessError>;

    async fn run_capture(
        &self,
        spec: ProcessSpec,
        cancel: CancellationToken,
    ) -> Result<CapturedOutput, ProcessError>;
}
