//! Toolchain installation.
//!
//! Installation is a sequence of verified steps: download every artifact,
//! verify its digest, unpack it, build the virtual environment, install the
//! wheels from the local directory, then run health checks. The set becomes
//! usable only after the last step passes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::Utc;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use watermelon_domain::{CapabilitySet, ToolchainComponentRecord, ToolchainRecord, ToolchainSetId};
use watermelon_engine_api::ToolchainPaths;
use watermelon_ports::{HttpClient, LogEntry, LogLevel, Logger, ProcessRunner, ProcessSpec};

use crate::archive::{extract_tar_gz, extract_zip};
use crate::health::{HealthChecker, HealthReport};
use crate::manifest::{ComponentKind, ToolchainManifest};
use crate::paths::{ToolchainLayout, ToolchainPathsResolver};

const MAX_COMPONENT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_WHEEL_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum InstallProgress {
    DownloadingManifest,
    VerifyingManifest,
    DownloadingComponent {
        component: String,
        downloaded: u64,
        total: u64,
    },
    Extracting {
        component: String,
    },
    CreatingVenv,
    InstallingPackages,
    HealthChecking,
    Completed {
        set_id: String,
    },
}

pub type ProgressSink = Arc<dyn Fn(InstallProgress) + Send + Sync>;

pub struct InstalledToolchain {
    pub record: ToolchainRecord,
    pub paths: ToolchainPaths,
    pub capabilities: CapabilitySet,
    pub health: HealthReport,
}

pub struct ToolchainManager {
    layout: ToolchainLayout,
    http: Arc<dyn HttpClient>,
    process: Arc<dyn ProcessRunner>,
    logger: Arc<dyn Logger>,
    data_dir: PathBuf,
}

impl ToolchainManager {
    pub fn new(
        data_dir: &Path,
        http: Arc<dyn HttpClient>,
        process: Arc<dyn ProcessRunner>,
        logger: Arc<dyn Logger>,
    ) -> Self {
        Self {
            layout: ToolchainLayout::new(data_dir),
            http,
            process,
            logger,
            data_dir: data_dir.to_path_buf(),
        }
    }

    pub fn layout(&self) -> &ToolchainLayout {
        &self.layout
    }

    pub fn resolver(&self) -> ToolchainPathsResolver {
        ToolchainPathsResolver::new(ToolchainLayout::new(&self.data_dir))
    }

    /// Downloads and verifies a manifest without installing anything.
    pub async fn fetch_manifest(
        &self,
        manifest_url: &str,
    ) -> Result<(ToolchainManifest, Vec<u8>, String), crate::manifest::ManifestError> {
        let signature_url = format!("{manifest_url}.sig");
        let raw = self
            .http
            .get_bytes(manifest_url, 4 * 1024 * 1024)
            .await
            .map_err(|error| crate::manifest::ManifestError::Malformed(error.to_string()))?;
        let signature = self
            .http
            .get_text(&signature_url, 16 * 1024)
            .await
            .map_err(|error| crate::manifest::ManifestError::Malformed(error.to_string()))?;
        let manifest = ToolchainManifest::parse_and_verify(&raw, &signature)?;
        manifest.validate_hashes()?;
        Ok((manifest, raw, signature))
    }

    /// Downloads and verifies a manifest, then installs the described set.
    pub async fn install(
        &self,
        manifest_url: &str,
        cancel: CancellationToken,
        progress: ProgressSink,
    ) -> Result<InstalledToolchain, String> {
        progress(InstallProgress::DownloadingManifest);
        let (manifest, raw, _signature) = self
            .fetch_manifest(manifest_url)
            .await
            .map_err(|error| error.to_string())?;
        progress(InstallProgress::VerifyingManifest);
        self.install_manifest(manifest, raw, cancel, progress).await
    }

    /// Installs an already fetched and verified manifest.
    ///
    /// Callers that must validate engine compatibility before touching the
    /// disk fetch the manifest first and hand it here.
    pub async fn install_manifest(
        &self,
        manifest: ToolchainManifest,
        raw: Vec<u8>,
        cancel: CancellationToken,
        progress: ProgressSink,
    ) -> Result<InstalledToolchain, String> {
        let set_id = manifest.set_id.clone();
        let set_dir = self.layout.set_dir(&set_id);
        if set_dir.exists() {
            std::fs::remove_dir_all(&set_dir).map_err(|error| error.to_string())?;
        }
        let download_dir = self.layout.download_dir(&set_id);
        std::fs::create_dir_all(&download_dir).map_err(|error| error.to_string())?;

        std::fs::write(self.layout.manifest_path(&set_id), &raw)
            .map_err(|error| error.to_string())?;

        let mut component_records = Vec::new();

        for component in &manifest.components {
            if cancel.is_cancelled() {
                return Err("installation canceled".to_string());
            }
            let archive_path = download_dir.join(format!("{}-{}", component.id, component.version));
            progress(InstallProgress::DownloadingComponent {
                component: component.id.clone(),
                downloaded: 0,
                total: component.size,
            });
            let progress_sink = progress.clone();
            let component_id = component.id.clone();
            let total = component.size;
            let callback: watermelon_ports::DownloadProgress =
                Arc::new(move |downloaded: u64, reported_total: u64| {
                    progress_sink(InstallProgress::DownloadingComponent {
                        component: component_id.clone(),
                        downloaded,
                        total: if reported_total > 0 {
                            reported_total
                        } else {
                            total
                        },
                    });
                });

            self.http
                .download_to_file(
                    &component.url,
                    &archive_path,
                    MAX_COMPONENT_BYTES,
                    Some(callback),
                )
                .await
                .map_err(|error| format!("{}: {error}", component.id))?;

            verify_file(&archive_path, &component.sha256)
                .await
                .map_err(|error| format!("{}: {error}", component.id))?;

            progress(InstallProgress::Extracting {
                component: component.id.clone(),
            });

            let component_dir = self.layout.component_dir(&set_id, &component.id);
            std::fs::create_dir_all(&component_dir).map_err(|error| error.to_string())?;

            match component.kind {
                ComponentKind::Zip => {
                    extract_zip(
                        &archive_path,
                        &component_dir,
                        component.archive_root.as_deref(),
                    )
                    .map_err(|error| format!("{}: {error}", component.id))?;
                }
                ComponentKind::TarGz => {
                    extract_tar_gz(
                        &archive_path,
                        &component_dir,
                        component.archive_root.as_deref(),
                    )
                    .map_err(|error| format!("{}: {error}", component.id))?;
                }
                ComponentKind::File => {
                    let target = component_dir.join(&component.executable);
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    std::fs::copy(&archive_path, &target).map_err(|error| error.to_string())?;
                }
            }

            let _ = std::fs::remove_file(&archive_path);

            component_records.push(ToolchainComponentRecord {
                component_id: component.id.clone(),
                version: component.version.clone(),
                path: component_dir.to_string_lossy().to_string(),
                license: component.license.clone(),
                source_url: component.source_url.clone(),
            });
        }

        if cancel.is_cancelled() {
            return Err("installation canceled".to_string());
        }

        let python_component = manifest
            .component(crate::manifest::ComponentRole::Python)
            .ok_or_else(|| "manifest has no python component".to_string())?;
        let python_dir = self.layout.component_dir(&set_id, &python_component.id);
        let python = python_dir.join(&python_component.executable);

        progress(InstallProgress::CreatingVenv);
        let venv_dir = self.layout.venv_dir(&set_id);
        let spec = ProcessSpec::new(python.clone(), &set_dir)
            .args(["-m", "venv", &venv_dir.to_string_lossy()])
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONUTF8", "1");
        let output = self
            .process
            .run_capture(spec, cancel.clone())
            .await
            .map_err(|error| error.to_string())?;
        if output.exit_code != Some(0) {
            return Err(format!("venv creation failed: {}", output.stderr.trim()));
        }

        let venv_python = venv_dir.join("Scripts").join("python.exe");
        if !venv_python.exists() {
            return Err("venv python was not created".to_string());
        }

        progress(InstallProgress::InstallingPackages);
        let wheels_dir = download_dir.join("wheels");
        std::fs::create_dir_all(&wheels_dir).map_err(|error| error.to_string())?;
        for package in &manifest.python_packages {
            // The published file name carries the wheel tags, and pip rejects a
            // wheel whose name does not follow the wheel specification. The
            // manifest is the authority for the exact name.
            let wheel_path = wheels_dir.join(&package.file);
            self.http
                .download_to_file(&package.url, &wheel_path, MAX_WHEEL_BYTES, None)
                .await
                .map_err(|error| format!("{}: {error}", package.id))?;
            verify_file(&wheel_path, &package.sha256)
                .await
                .map_err(|error| format!("{}: {error}", package.id))?;
        }

        let mut pip_args: Vec<String> = vec![
            "-m".to_string(),
            "pip".to_string(),
            "install".to_string(),
            "--no-index".to_string(),
            "--find-links".to_string(),
            wheels_dir.to_string_lossy().to_string(),
            "--disable-pip-version-check".to_string(),
            "--no-warn-script-location".to_string(),
        ];
        pip_args.extend(manifest.python_install.iter().cloned());

        let spec = ProcessSpec::new(venv_python.clone(), &set_dir)
            .args(pip_args)
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONUTF8", "1")
            .env("PIP_NO_INPUT", "1");
        let output = self
            .process
            .run_capture(spec, cancel.clone())
            .await
            .map_err(|error| error.to_string())?;
        if output.exit_code != Some(0) {
            return Err(format!(
                "package installation failed: {}",
                output.stderr.trim()
            ));
        }

        let _ = std::fs::remove_dir_all(&wheels_dir);

        let (paths, capabilities) = self
            .resolver()
            .resolve(&set_id, &manifest)
            .ok_or_else(|| "installed toolchain is incomplete".to_string())?;

        progress(InstallProgress::HealthChecking);
        let checker = HealthChecker::new(self.process.clone());
        let health = checker.check(&paths, &self.data_dir).await;

        self.logger.log(
            LogEntry::new(
                if health.healthy {
                    LogLevel::Info
                } else {
                    LogLevel::Error
                },
                "toolchain",
                "toolchain health check completed",
            )
            .field("set_id", set_id.clone())
            .field("summary", health.summary()),
        );

        if !health.healthy {
            return Err(format!(
                "toolchain health check failed: {}",
                health.summary()
            ));
        }

        let record = ToolchainRecord {
            set_id: set_id.clone(),
            manifest_json: serde_json::to_string(&manifest).map_err(|error| error.to_string())?,
            installed_at: Utc::now(),
            active: true,
            health: health.summary(),
            components: component_records,
        };

        progress(InstallProgress::Completed {
            set_id: set_id.clone(),
        });

        let capabilities: CapabilitySet = capabilities;
        Ok(InstalledToolchain {
            record,
            paths,
            capabilities,
            health,
        })
    }

    /// Re-runs health checks for an installed set without downloading anything.
    pub async fn check_installed(
        &self,
        manifest: &ToolchainManifest,
        set_id: &str,
    ) -> Result<HealthReport, String> {
        let (paths, _) = self
            .resolver()
            .resolve(set_id, manifest)
            .ok_or_else(|| "installed toolchain is incomplete".to_string())?;
        let checker = HealthChecker::new(self.process.clone());
        Ok(checker.check(&paths, &self.data_dir).await)
    }

    /// Removes a set directory.
    pub fn remove(&self, set_id: &str) -> Result<(), String> {
        self.layout
            .remove_set(set_id)
            .map_err(|error| error.to_string())
    }

    /// Lists installed sets on disk.
    pub fn installed_sets(&self) -> Result<Vec<String>, String> {
        self.layout
            .installed_sets()
            .map_err(|error| error.to_string())
    }

    /// Identifier used when a caller needs a fresh set id for diagnostics.
    pub fn new_set_id() -> ToolchainSetId {
        ToolchainSetId::new()
    }
}

async fn verify_file(path: &Path, expected_hex: &str) -> Result<(), String> {
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hex::encode(hasher.finalize());
    if digest.eq_ignore_ascii_case(expected_hex) {
        Ok(())
    } else {
        Err(format!(
            "digest mismatch: expected {expected_hex}, got {digest}"
        ))
    }
}
