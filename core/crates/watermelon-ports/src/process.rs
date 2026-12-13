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

/// Maximum bytes kept for one output line when a spec does not override it.
pub const DEFAULT_MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Environment overrides. `None` removes a variable from the child.
    pub env: Vec<(String, Option<String>)>,
    pub stdin_null: bool,
    /// Maximum bytes kept for one output line. A JSON document printed on one
    /// line needs a larger value than progress output.
    pub max_line_bytes: usize,
}

impl std::fmt::Debug for ProcessSpec {
    /// Formats the spec without printing credential-bearing values. Argument
    /// lists and environment entries reach logs and crash reports, so a proxy
    /// password or a cookie path must never appear there.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let environment: Vec<(String, Option<String>)> = self
            .env
            .iter()
            .map(|(key, value)| {
                let secret = is_secret_key(key);
                (
                    key.clone(),
                    value.as_ref().map(|value| {
                        if secret {
                            "[redacted]".to_string()
                        } else {
                            value.clone()
                        }
                    }),
                )
            })
            .collect();
        formatter
            .debug_struct("ProcessSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field("env", &environment)
            .field("stdin_null", &self.stdin_null)
            .field("max_line_bytes", &self.max_line_bytes)
            .finish()
    }
}

/// Environment names whose values are credentials.
fn is_secret_key(key: &str) -> bool {
    let lowercase = key.to_ascii_lowercase();
    lowercase.contains("proxy")
        || lowercase.contains("token")
        || lowercase.contains("password")
        || lowercase.contains("secret")
        || lowercase.contains("cookie")
}

impl ProcessSpec {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            stdin_null: true,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
        }
    }

    /// Raises or lowers the per-line output limit for this process.
    pub fn with_max_line_bytes(mut self, value: usize) -> Self {
        self.max_line_bytes = value.max(1);
        self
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
