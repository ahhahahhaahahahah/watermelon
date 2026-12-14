//! Toolchain health checks.
//!
//! Every check runs a real artifact. A declared version is never trusted; the
//! installed binary is executed and asked for its version. The checks also
//! prove that the adapter can call the engine the way it does in production, so
//! an upstream option change fails at install time instead of during a
//! download.

use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use watermelon_domain::Capability;
use watermelon_engine_api::ToolchainPaths;
use watermelon_ports::{ProcessRunner, ProcessSpec};

#[derive(Debug, Clone)]
pub struct HealthReport {
    pub healthy: bool,
    pub checks: Vec<HealthCheck>,
}

#[derive(Debug, Clone)]
pub struct HealthCheck {
    pub component: String,
    pub passed: bool,
    pub detail: String,
}

impl HealthReport {
    pub fn summary(&self) -> String {
        if self.healthy {
            return "healthy".to_string();
        }
        self.checks
            .iter()
            .filter(|check| !check.passed)
            .map(|check| format!("{}: {}", check.component, check.detail))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn capabilities(&self) -> Vec<Capability> {
        self.checks
            .iter()
            .filter(|check| check.passed)
            .filter_map(|check| Capability::parse(&check.component))
            .collect()
    }
}

pub struct HealthChecker {
    process: Arc<dyn ProcessRunner>,
}

impl HealthChecker {
    pub fn new(process: Arc<dyn ProcessRunner>) -> Self {
        Self { process }
    }

    async fn run_version(
        &self,
        program: &Path,
        args: &[&str],
        cwd: &Path,
        path_value: &str,
    ) -> Result<String, String> {
        let spec = ProcessSpec::new(program.to_path_buf(), cwd.to_path_buf())
            .args(args.iter().map(|value| value.to_string()))
            .env("PATH", path_value);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(120),
            self.process.run_capture(spec, CancellationToken::new()),
        )
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|error| error.to_string())?;
        if output.exit_code == Some(0) {
            Ok(format!("{}{}", output.stdout, output.stderr)
                .trim()
                .to_string())
        } else {
            Err(format!(
                "exit code {:?}: {}",
                output.exit_code,
                output.stderr.trim()
            ))
        }
    }

    async fn python_import(
        &self,
        python: &Path,
        module: &str,
        cwd: &Path,
        path_value: &str,
    ) -> Result<String, String> {
        let spec = ProcessSpec::new(python.to_path_buf(), cwd.to_path_buf())
            .args([
                "-c".to_string(),
                format!("import {module}; print(getattr({module}, '__version__', 'ok'))"),
            ])
            .env("PATH", path_value);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(120),
            self.process.run_capture(spec, CancellationToken::new()),
        )
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|error| error.to_string())?;
        if output.exit_code == Some(0) {
            Ok(output.stdout.trim().to_string())
        } else {
            Err(output.stderr.trim().to_string())
        }
    }

    /// Runs every check. The report is healthy only if the required components
    /// pass; optional components degrade capabilities instead of failing.
    pub async fn check(&self, paths: &ToolchainPaths, data_dir: &Path) -> HealthReport {
        let mut checks = Vec::new();
        let path_value = paths.path_value();

        let python = self
            .run_version(&paths.venv_python, &["--version"], data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "python".to_string(),
            passed: python.is_ok(),
            detail: python.unwrap_or_else(|error| error),
        });

        let ytdlp = self
            .run_version(
                &paths.venv_python,
                &["-m", "yt_dlp", "--version"],
                data_dir,
                &path_value,
            )
            .await;
        checks.push(HealthCheck {
            component: "yt_dlp".to_string(),
            passed: ytdlp.is_ok(),
            detail: ytdlp.unwrap_or_else(|error| error),
        });

        // The adapter always passes these options. An upstream release that
        // removes or renames one of them would fail every download, so the set
        // is exercised here, before the toolchain is activated.
        let ytdlp_flags = self
            .run_version(
                &paths.venv_python,
                &[
                    "-m",
                    "yt_dlp",
                    "--ignore-config",
                    "--no-color",
                    "--js-runtimes",
                    "deno",
                    "--no-remote-components",
                    "--version",
                ],
                data_dir,
                &path_value,
            )
            .await;
        checks.push(HealthCheck {
            component: "yt_dlp_flags".to_string(),
            passed: ytdlp_flags.is_ok(),
            detail: ytdlp_flags.unwrap_or_else(|error| error),
        });

        let ffmpeg = self
            .run_version(&paths.ffmpeg, &["-version"], data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "ffmpeg".to_string(),
            passed: ffmpeg.is_ok(),
            detail: ffmpeg.unwrap_or_else(|error| error),
        });

        let ffprobe = self
            .run_version(&paths.ffprobe, &["-version"], data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "ffprobe".to_string(),
            passed: ffprobe.is_ok(),
            detail: ffprobe.unwrap_or_else(|error| error),
        });

        let ffmpeg_functional = self.ffmpeg_functional(paths, data_dir, &path_value).await;
        checks.push(HealthCheck {
            component: "ffmpeg_functional".to_string(),
            passed: ffmpeg_functional.is_ok(),
            detail: ffmpeg_functional.unwrap_or_else(|error| error),
        });

        let curl_cffi = self
            .python_import(&paths.venv_python, "curl_cffi", data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "curl_cffi".to_string(),
            passed: curl_cffi.is_ok(),
            detail: curl_cffi.unwrap_or_else(|error| error),
        });

        let mutagen = self
            .python_import(&paths.venv_python, "mutagen", data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "mutagen".to_string(),
            passed: mutagen.is_ok(),
            detail: mutagen.unwrap_or_else(|error| error),
        });

        // The YouTube extractor needs the challenge solver to receive video
        // streams; without it every video request fails with an unavailable
        // format. The component name is the capability name, so the report can
        // be mapped back to `Capability::Ejs`.
        let ejs = self
            .python_import(&paths.venv_python, "yt_dlp_ejs", data_dir, &path_value)
            .await;
        checks.push(HealthCheck {
            component: "ejs".to_string(),
            passed: ejs.is_ok(),
            detail: ejs.unwrap_or_else(|error| error),
        });

        match &paths.deno {
            Some(deno) => {
                let result = self
                    .run_version(deno, &["--version"], data_dir, &path_value)
                    .await;
                checks.push(HealthCheck {
                    component: "deno".to_string(),
                    passed: result.is_ok(),
                    detail: result.unwrap_or_else(|error| error),
                });
            }
            None => checks.push(HealthCheck {
                component: "deno".to_string(),
                passed: false,
                detail: "the deno runtime is not installed".to_string(),
            }),
        }

        if let Some(aria2c) = &paths.aria2c {
            let result = self
                .run_version(aria2c, &["--version"], data_dir, &path_value)
                .await;
            checks.push(HealthCheck {
                component: "aria2c".to_string(),
                passed: result.is_ok(),
                detail: result.unwrap_or_else(|error| error),
            });
        }

        // The adapter always asks for the bundled Deno runtime to solve the
        // JavaScript challenge. A set without it cannot download YouTube video,
        // so it must not be reported as healthy.
        let required = [
            "python",
            "yt_dlp",
            "yt_dlp_flags",
            "ffmpeg",
            "ffprobe",
            "ffmpeg_functional",
            "ejs",
            "deno",
        ];
        let healthy = checks
            .iter()
            .filter(|check| required.contains(&check.component.as_str()))
            .all(|check| check.passed);

        HealthReport { healthy, checks }
    }

    /// Encodes a tiny video and remuxes it, proving that the ffmpeg build can
    /// actually produce output, not merely print a version.
    async fn ffmpeg_functional(
        &self,
        paths: &ToolchainPaths,
        data_dir: &Path,
        path_value: &str,
    ) -> Result<String, String> {
        let sandbox = data_dir
            .join("health")
            .join(format!("ffmpeg-{}", uuid_like()));
        std::fs::create_dir_all(&sandbox).map_err(|error| error.to_string())?;
        let output_file = sandbox.join("probe.mp4");

        let spec = ProcessSpec::new(paths.ffmpeg.clone(), sandbox.clone())
            .args([
                "-hide_banner".to_string(),
                "-loglevel".to_string(),
                "error".to_string(),
                "-f".to_string(),
                "lavfi".to_string(),
                "-i".to_string(),
                "testsrc=size=64x64:rate=10:duration=1".to_string(),
                "-f".to_string(),
                "lavfi".to_string(),
                "-i".to_string(),
                "sine=frequency=440:duration=1".to_string(),
                "-c:v".to_string(),
                "mpeg4".to_string(),
                "-c:a".to_string(),
                "aac".to_string(),
                "-shortest".to_string(),
                "-y".to_string(),
                output_file.to_string_lossy().to_string(),
            ])
            .env("PATH", path_value);

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(180),
            self.process.run_capture(spec, CancellationToken::new()),
        )
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|error| error.to_string())?;

        let produced = output_file
            .metadata()
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let _ = std::fs::remove_dir_all(&sandbox);

        if result.exit_code == Some(0) && produced > 0 {
            Ok(format!("{produced} bytes"))
        } else {
            Err(format!(
                "exit {:?}: {}",
                result.exit_code,
                result.stderr.trim()
            ))
        }
    }
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}
