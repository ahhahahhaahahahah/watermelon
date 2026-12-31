//! Process runner with Windows Job Objects.
//!
//! A job object is created for every child. `KILL_ON_JOB_CLOSE` means the whole
//! tree, including an ffmpeg spawned by yt-dlp, dies when the job is closed or
//! terminated. Output is read line by line with a hard line length.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;
use tokio_util::sync::CancellationToken;
use watermelon_ports::{
    CapturedOutput, LineSink, ProcessError, ProcessResult, ProcessRunner, ProcessSpec, StreamKind,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

struct JobHandle(HANDLE);

// A kernel handle is a process-wide identifier, not a pointer into thread-local
// memory. Every Win32 call used here (CloseHandle, TerminateJobObject,
// AssignProcessToJobObject) is safe to invoke from any thread, so the wrapper
// can cross an await point inside a Send future.
unsafe impl Send for JobHandle {}
unsafe impl Sync for JobHandle {}

impl Drop for JobHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn create_job() -> Option<JobHandle> {
    unsafe {
        let handle = match CreateJobObjectW(None, PCWSTR::null()) {
            Ok(handle) => handle,
            Err(_) => return None,
        };
        if handle.is_invalid() {
            return None;
        }
        let mut information = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        information.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        let result = SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &information as *const _ as *const core::ffi::c_void,
            size,
        );
        if result.is_err() {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(JobHandle(handle))
    }
}

fn assign_to_job(job: &JobHandle, child: &Child) {
    if let Some(raw) = child.raw_handle() {
        unsafe {
            let _ = AssignProcessToJobObject(job.0, HANDLE(raw));
        }
    }
}

fn terminate_job(job: &JobHandle) {
    unsafe {
        let _ = TerminateJobObject(job.0, 1);
    }
}

fn build_command(spec: &ProcessSpec) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(&spec.program);
    command.args(&spec.args);
    command.current_dir(&spec.cwd);
    for (key, value) in &spec.env {
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
    }
    if spec.stdin_null {
        command.stdin(Stdio::null());
    }
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    command.kill_on_drop(true);
    command
}

async fn pump<R>(mut reader: R, stream: StreamKind, sink: LineSink, max_line_bytes: usize)
where
    R: AsyncRead + Unpin,
{
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => {
                if !buffer.is_empty() || truncated {
                    while matches!(buffer.last(), Some(b'\r')) {
                        buffer.pop();
                    }
                    sink(stream, String::from_utf8_lossy(&buffer).to_string());
                }
                break;
            }
            Ok(read) => {
                for &byte in &chunk[..read] {
                    if byte == b'\n' {
                        while matches!(buffer.last(), Some(b'\r')) {
                            buffer.pop();
                        }
                        sink(stream, String::from_utf8_lossy(&buffer).to_string());
                        buffer.clear();
                        truncated = false;
                    } else if !truncated {
                        if buffer.len() < max_line_bytes {
                            buffer.push(byte);
                        } else {
                            // The line exceeded the limit. Keep the bounded
                            // prefix and discard the remainder until newline so
                            // an endless line cannot grow memory without limit.
                            truncated = true;
                        }
                    }
                }
            }
            Err(_) => break,
        }
    }
}

fn spawn_error(spec: &ProcessSpec, error: std::io::Error) -> ProcessError {
    ProcessError::Spawn {
        program: spec.program.to_string_lossy().to_string(),
        message: error.to_string(),
    }
}

pub struct WindowsProcessRunner;

#[async_trait]
impl ProcessRunner for WindowsProcessRunner {
    async fn run_streaming(
        &self,
        spec: ProcessSpec,
        cancel: CancellationToken,
        sink: LineSink,
    ) -> Result<ProcessResult, ProcessError> {
        let mut command = build_command(&spec);
        let mut child = command.spawn().map_err(|error| spawn_error(&spec, error))?;

        let job = create_job();
        if let Some(job) = &job {
            assign_to_job(job, &child);
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_sink = sink.clone();
        let stderr_sink = sink.clone();
        let max_line_bytes = spec.max_line_bytes;
        let stdout_task = stdout.map(|stream| {
            tokio::spawn(pump(
                stream,
                StreamKind::Stdout,
                stdout_sink,
                max_line_bytes,
            ))
        });
        let stderr_task = stderr.map(|stream| {
            tokio::spawn(pump(
                stream,
                StreamKind::Stderr,
                stderr_sink,
                max_line_bytes,
            ))
        });

        let mut canceled = false;
        let status: Option<std::process::ExitStatus> = tokio::select! {
            result = child.wait() => Some(result.map_err(|error| ProcessError::Io(error.to_string()))?),
            _ = cancel.cancelled() => {
                canceled = true;
                if let Some(job) = &job {
                    terminate_job(job);
                }
                let _ = child.start_kill();
                let _ = child.wait().await;
                None
            }
        };

        if let Some(task) = stdout_task {
            let _ = task.await;
        }
        if let Some(task) = stderr_task {
            let _ = task.await;
        }

        Ok(ProcessResult {
            exit_code: status.and_then(|value| value.code()),
            canceled,
        })
    }

    async fn run_capture(
        &self,
        spec: ProcessSpec,
        cancel: CancellationToken,
    ) -> Result<CapturedOutput, ProcessError> {
        let stdout: Arc<std::sync::Mutex<String>> = Arc::new(std::sync::Mutex::new(String::new()));
        let stderr: Arc<std::sync::Mutex<String>> = Arc::new(std::sync::Mutex::new(String::new()));
        let stdout_sink = stdout.clone();
        let stderr_sink = stderr.clone();
        let sink: LineSink = Arc::new(move |stream, line| match stream {
            StreamKind::Stdout => {
                if let Ok(mut buffer) = stdout_sink.lock() {
                    buffer.push_str(&line);
                    buffer.push('\n');
                }
            }
            StreamKind::Stderr => {
                if let Ok(mut buffer) = stderr_sink.lock() {
                    buffer.push_str(&line);
                    buffer.push('\n');
                }
            }
        });

        let result = self.run_streaming(spec, cancel, sink).await?;
        let stdout = stdout.lock().map(|value| value.clone()).unwrap_or_default();
        let stderr = stderr.lock().map(|value| value.clone()).unwrap_or_default();
        Ok(CapturedOutput {
            exit_code: result.exit_code,
            stdout,
            stderr,
            canceled: result.canceled,
        })
    }
}

/// Builds an isolated environment for a toolchain process.
pub fn toolchain_environment(
    bin_dirs: &[PathBuf],
    extra: Vec<(String, String)>,
) -> Vec<(String, Option<String>)> {
    let mut parts: Vec<String> = bin_dirs
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    if let Ok(system) = std::env::var("PATH") {
        parts.push(system);
    }
    let mut environment = vec![("PATH".to_string(), Some(parts.join(";")))];
    environment.extend(extra.into_iter().map(|(key, value)| (key, Some(value))));
    environment
}
