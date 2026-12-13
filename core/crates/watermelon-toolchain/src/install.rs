//! Toolchain resolution and installation.
//!
//! Resolution asks every upstream channel for its newest release, downloads the
//! artifacts once into a scratch directory, resolves the Python packages with
//! the real target interpreter, and builds a manifest. Installation consumes
//! that manifest, verifies every digest again, unpacks into a versioned
//! directory, builds the virtual environment, installs the wheels offline and
//! runs health checks.
//!
//! Nothing is fetched from the application repository: components come from
//! their authors' GitHub releases and Python packages from PyPI. Versions are
//! never pinned by the application, so the toolchain moves independently.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use watermelon_domain::{CapabilitySet, ToolchainComponentRecord, ToolchainRecord, ToolchainSetId};
use watermelon_engine_api::ToolchainPaths;
use watermelon_ports::{HttpClient, LogEntry, LogLevel, Logger, ProcessRunner, ProcessSpec};

use crate::archive::{extract_tar_gz, extract_zip};
use crate::health::{HealthChecker, HealthReport};
use crate::manifest::{
    ComponentKind, ComponentRole, ManifestComponent, ManifestPythonPackage, ToolchainManifest,
    MANIFEST_FORMAT,
};
use crate::paths::{ToolchainLayout, ToolchainPathsResolver};
use crate::policy::{normalize, GithubComponent, ToolchainPolicy};

const MAX_COMPONENT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_RELEASE_HTML: u64 = 16 * 1024 * 1024;
const MAX_CHECKSUM_BYTES: u64 = 1024 * 1024;
const MAX_PYPI_JSON: u64 = 32 * 1024 * 1024;
const LATEST_TTL_HOURS: i64 = 12;
const PYPI_URL: &str = "https://pypi.org/pypi";

#[derive(Debug, Clone)]
pub enum InstallProgress {
    /// Asking upstream channels for their newest release.
    Resolving,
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

/// A resolved set: the manifest, its serialized form and the scratch directory
/// holding every verified archive and wheel the installation needs.
pub struct ResolvedToolchain {
    pub manifest: ToolchainManifest,
    pub raw: Vec<u8>,
    pub download_dir: PathBuf,
}

/// Newest published versions of every component, used for update checks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatestVersions {
    pub components: BTreeMap<String, String>,
    /// Newest published version of every Python package, keyed by the PEP 503
    /// normalized name.
    #[serde(default)]
    pub python: BTreeMap<String, String>,
    pub checked_at: DateTime<Utc>,
}

impl LatestVersions {
    /// Component ids whose installed version differs from the newest one.
    pub fn differs(&self, manifest: &ToolchainManifest) -> Vec<String> {
        let mut changed = Vec::new();
        for component in &manifest.components {
            if let Some(latest) = self.components.get(&component.id) {
                if latest != &component.version {
                    changed.push(component.id.clone());
                }
            }
        }
        for package in &manifest.python_packages {
            if let Some(latest) = self.python.get(&normalize(&package.id)) {
                if latest != &package.version {
                    changed.push(package.id.clone());
                }
            }
        }
        changed.sort();
        changed.dedup();
        changed
    }
}

/// One component resolved from a GitHub release.
struct ChannelComponent {
    version: String,
    name: String,
    url: String,
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PypiDocument {
    info: PypiInfo,
    #[serde(default)]
    urls: Vec<PypiFile>,
}

#[derive(Debug, Deserialize)]
struct PypiInfo {
    version: String,
}

#[derive(Debug, Deserialize)]
struct PypiFile {
    filename: String,
    url: String,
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

    /// Resolves the newest toolchain and downloads every artifact once.
    ///
    /// The Python archive is downloaded and extracted first because `pip`
    /// resolves the wheels with the real target interpreter. Every other
    /// archive is downloaded in the same pass, so installation never fetches
    /// anything again. Artifacts stay in the scratch directory until the set is
    /// installed: a failed attempt must not touch a set that is already active.
    pub async fn resolve_latest(
        &self,
        cancel: CancellationToken,
        progress: ProgressSink,
    ) -> Result<ResolvedToolchain, String> {
        progress(InstallProgress::Resolving);
        let policy = ToolchainPolicy::load()?;

        let work = self.layout.work_dir();
        if work.exists() {
            std::fs::remove_dir_all(&work).map_err(|error| error.to_string())?;
        }
        std::fs::create_dir_all(&work).map_err(|error| error.to_string())?;
        let download_dir = work.join("download");
        std::fs::create_dir_all(&download_dir).map_err(|error| error.to_string())?;

        let mut components = Vec::new();
        for component in policy.components() {
            if cancel.is_cancelled() {
                return Err("toolchain resolution canceled".to_string());
            }
            let channel = self.latest_component(component).await?;
            let kind = kind_for(&channel.name)?;
            let file = channel.name.clone();
            let target = download_dir.join(&file);

            let progress_sink = progress.clone();
            let component_id = component.id.clone();
            let callback: watermelon_ports::DownloadProgress =
                Arc::new(move |downloaded: u64, reported_total: u64| {
                    progress_sink(InstallProgress::DownloadingComponent {
                        component: component_id.clone(),
                        downloaded,
                        total: reported_total,
                    });
                });

            self.http
                .download_to_file(&channel.url, &target, MAX_COMPONENT_BYTES, Some(callback))
                .await
                .map_err(|error| format!("{}: {error}", component.id))?;

            let sha256 = file_sha256(&target).await?;
            if let Some(expected) = &channel.sha256 {
                if !sha256.eq_ignore_ascii_case(expected) {
                    return Err(format!(
                        "{}: digest mismatch, upstream declared {expected}",
                        component.id
                    ));
                }
            }
            let size = std::fs::metadata(&target)
                .map(|metadata| metadata.len())
                .unwrap_or(0);

            components.push(ManifestComponent {
                id: component.id.clone(),
                role: component.role,
                version: channel.version,
                kind,
                file,
                url: channel.url,
                sha256,
                size,
                executable: component.executable.clone(),
                license: component.license.clone(),
                source_url: component.source_url.clone(),
            });
        }

        let python_component = components
            .iter()
            .find(|component| component.role == ComponentRole::Python)
            .ok_or_else(|| "resolved toolchain has no python component".to_string())?
            .clone();
        let python_dir = work.join("python");
        extract_tar_gz(
            &download_dir.join(&python_component.file),
            &python_dir,
            None,
        )
        .map_err(|error| format!("python: {error}"))?;
        normalize_component(&python_dir, &python_component.executable)?;
        let python = python_dir.join(&python_component.executable);
        if !python.is_file() {
            return Err("python executable is missing after extraction".to_string());
        }

        let wheels = download_dir.join("wheels");
        std::fs::create_dir_all(&wheels).map_err(|error| error.to_string())?;
        let mut arguments: Vec<String> = vec![
            "-m".to_string(),
            "pip".to_string(),
            "download".to_string(),
            "--dest".to_string(),
            wheels.to_string_lossy().to_string(),
            "--only-binary=:all:".to_string(),
            "--disable-pip-version-check".to_string(),
            "--no-cache-dir".to_string(),
        ];
        arguments.extend(policy.requirements.iter().cloned());
        let spec = ProcessSpec::new(python.clone(), work.clone())
            .args(arguments)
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
                "package resolution failed: {}",
                output.stderr.trim()
            ));
        }

        let mut packages = Vec::new();
        for entry in std::fs::read_dir(&wheels).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.extension().and_then(|value| value.to_str()) != Some("whl") {
                continue;
            }
            let file = path
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or_else(|| format!("cannot read the wheel name of {}", path.display()))?
                .to_string();
            let (id, version) = wheel_metadata(&path)?;
            let sha256 = file_sha256(&path).await?;
            let url = self.pypi_file_url(&id, &version, &file).await;
            packages.push(ManifestPythonPackage {
                license: policy.license_for(&id),
                source_url: policy.source_for(&id),
                id,
                version,
                file,
                url,
                sha256,
            });
        }
        if packages.is_empty() {
            return Err("pip resolved no packages".to_string());
        }
        packages.sort_by_key(|left| normalize(&left.id));

        let ytdlp_version = packages
            .iter()
            .find(|package| normalize(&package.id) == "yt-dlp")
            .map(|package| package.version.clone())
            .ok_or_else(|| "resolved packages do not include yt-dlp".to_string())?;
        let set_id = format!(
            "toolchain-{}-ytdlp-{}-{}",
            python_component.version,
            ytdlp_version,
            fingerprint(&components, &packages)
        );

        let manifest = ToolchainManifest {
            format: MANIFEST_FORMAT,
            set_id: set_id.clone(),
            created_at: Utc::now().to_rfc3339(),
            components,
            python_install: packages
                .iter()
                .map(|package| format!("{}=={}", package.id, package.version))
                .collect(),
            python_packages: packages,
        };
        manifest
            .validate_hashes()
            .map_err(|error| error.to_string())?;
        let raw = manifest.to_bytes().map_err(|error| error.to_string())?;

        self.logger.log(
            LogEntry::new(LogLevel::Info, "toolchain", "toolchain resolved")
                .field("set_id", set_id)
                .field(
                    "yt_dlp",
                    manifest
                        .python_package("yt-dlp")
                        .map(|package| package.version.clone())
                        .unwrap_or_default(),
                ),
        );

        Ok(ResolvedToolchain {
            manifest,
            raw,
            download_dir,
        })
    }

    /// Installs an already resolved set.
    ///
    /// Every archive is verified again against the manifest, because the
    /// manifest is the authority for what is installed and a file can change
    /// between resolution and extraction. A failed attempt removes the
    /// half-written set directory so the next attempt starts clean.
    pub async fn install_resolved(
        &self,
        resolved: ResolvedToolchain,
        cancel: CancellationToken,
        progress: ProgressSink,
    ) -> Result<InstalledToolchain, String> {
        let set_id = resolved.manifest.set_id.clone();
        let work = resolved.download_dir.parent().map(Path::to_path_buf);
        let result = self
            .install_resolved_inner(resolved, cancel, progress)
            .await;
        if result.is_err() {
            let _ = self.layout.remove_set(&set_id);
            if let Some(work) = work {
                let _ = std::fs::remove_dir_all(work);
            }
        }
        result
    }

    async fn install_resolved_inner(
        &self,
        resolved: ResolvedToolchain,
        cancel: CancellationToken,
        progress: ProgressSink,
    ) -> Result<InstalledToolchain, String> {
        let ResolvedToolchain {
            manifest,
            raw,
            download_dir,
        } = resolved;
        let set_id = manifest.set_id.clone();
        let set_dir = self.layout.set_dir(&set_id);
        if set_dir.exists() {
            std::fs::remove_dir_all(&set_dir).map_err(|error| error.to_string())?;
        }
        std::fs::create_dir_all(&set_dir).map_err(|error| error.to_string())?;
        std::fs::write(self.layout.manifest_path(&set_id), &raw)
            .map_err(|error| error.to_string())?;

        let mut component_records = Vec::new();
        for component in &manifest.components {
            if cancel.is_cancelled() {
                return Err("installation canceled".to_string());
            }
            progress(InstallProgress::Extracting {
                component: component.id.clone(),
            });
            let archive = download_dir.join(&component.file);
            verify_file(&archive, &component.sha256).await?;

            let component_dir = self.layout.component_dir(&set_id, &component.id);
            if component_dir.exists() {
                std::fs::remove_dir_all(&component_dir).map_err(|error| error.to_string())?;
            }
            std::fs::create_dir_all(&component_dir).map_err(|error| error.to_string())?;
            match component.kind {
                ComponentKind::Zip => extract_zip(&archive, &component_dir, None),
                ComponentKind::TarGz => extract_tar_gz(&archive, &component_dir, None),
                ComponentKind::File => {
                    let target = component_dir.join(&component.executable);
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                    }
                    std::fs::copy(&archive, &target).map_err(|error| error.to_string())?;
                    Ok(())
                }
            }
            .map_err(|error| format!("{}: {error}", component.id))?;

            normalize_component(&component_dir, &component.executable)?;

            component_records.push(ToolchainComponentRecord {
                component_id: component.id.clone(),
                version: component.version.clone(),
                path: component_dir.to_string_lossy().to_string(),
                license: component.license.clone(),
                source_url: component.source_url.clone(),
            });
        }

        let python_component = manifest
            .component(ComponentRole::Python)
            .ok_or_else(|| "manifest has no python component".to_string())?;
        let python_dir = self.layout.component_dir(&set_id, &python_component.id);
        let python = python_dir.join(&python_component.executable);

        progress(InstallProgress::CreatingVenv);
        let venv_dir = self.layout.venv_dir(&set_id);
        if venv_dir.exists() {
            std::fs::remove_dir_all(&venv_dir).map_err(|error| error.to_string())?;
        }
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

        if let Some(work) = download_dir.parent() {
            let _ = std::fs::remove_dir_all(work);
        }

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

        let capabilities: CapabilitySet = capabilities;
        Ok(InstalledToolchain {
            record,
            paths,
            capabilities,
            health,
        })
    }

    /// Reads the newest published version of every component without
    /// downloading anything. The result is cached for a few hours so a restart
    /// loop does not repeat every channel request.
    pub async fn latest_versions(&self) -> Result<LatestVersions, String> {
        self.latest_versions_cached(true).await
    }

    /// Reads the newest published version of every component, ignoring the
    /// cache. Used when an explicit update was requested, so a stale cache can
    /// never hide a release.
    pub async fn latest_versions_fresh(&self) -> Result<LatestVersions, String> {
        self.latest_versions_cached(false).await
    }

    async fn latest_versions_cached(&self, allow_cache: bool) -> Result<LatestVersions, String> {
        let cache_path = self.layout.root().join("latest.json");
        if allow_cache {
            if let Ok(raw) = std::fs::read_to_string(&cache_path) {
                if let Ok(cached) = serde_json::from_str::<LatestVersions>(&raw) {
                    if Utc::now() - cached.checked_at < Duration::hours(LATEST_TTL_HOURS) {
                        return Ok(cached);
                    }
                }
            }
        }

        let policy = ToolchainPolicy::load()?;
        let mut components = BTreeMap::new();
        for component in policy.components() {
            let channel = self.latest_component(component).await?;
            components.insert(component.id.clone(), channel.version);
        }

        let mut python = BTreeMap::new();
        for requirement in &policy.requirements {
            let name = normalize(requirement);
            let url = format!("{PYPI_URL}/{name}/json");
            let text = self
                .http
                .get_text(&url, MAX_PYPI_JSON)
                .await
                .map_err(|error| format!("{name}: {error}"))?;
            let document: PypiDocument =
                serde_json::from_str(&text).map_err(|error| format!("{name}: {error}"))?;
            python.insert(name, document.info.version);
        }

        let latest = LatestVersions {
            components,
            python,
            checked_at: Utc::now(),
        };
        let _ = std::fs::create_dir_all(self.layout.root());
        if let Ok(raw) = serde_json::to_string_pretty(&latest) {
            let _ = std::fs::write(&cache_path, raw);
        }
        Ok(latest)
    }

    /// Reads the direct PyPI URL of an exact wheel.
    ///
    /// The URL is informational: installation uses the wheel that `pip`
    /// downloaded and the SHA-256 computed from it. A failed lookup therefore
    /// falls back to the project page instead of failing the resolution.
    async fn pypi_file_url(&self, name: &str, version: &str, file: &str) -> String {
        let fallback = format!("https://pypi.org/project/{name}/{version}/");
        let url = format!("{PYPI_URL}/{}/{}/json", normalize(name), version);
        let text = match self.http.get_text(&url, MAX_PYPI_JSON).await {
            Ok(text) => text,
            Err(error) => {
                self.logger.log(
                    LogEntry::new(LogLevel::Debug, "toolchain", "pypi file lookup failed")
                        .field("package", name.to_string())
                        .field("error", error.to_string()),
                );
                return fallback;
            }
        };
        match serde_json::from_str::<PypiDocument>(&text) {
            Ok(document) => document
                .urls
                .iter()
                .find(|entry| entry.filename == file)
                .map(|entry| entry.url.clone())
                .unwrap_or(fallback),
            Err(error) => {
                self.logger.log(
                    LogEntry::new(LogLevel::Debug, "toolchain", "pypi document is invalid")
                        .field("package", name.to_string())
                        .field("error", error.to_string()),
                );
                fallback
            }
        }
    }

    /// Resolves the newest tag of a repository without the GitHub API.
    ///
    /// The API has a small anonymous quota shared per address, so the channel
    /// follows the `releases/latest` redirect instead. The redirect target is
    /// the tag page, which is all the resolver needs.
    async fn latest_tag(&self, repository: &str) -> Result<String, String> {
        let url = format!("https://github.com/{repository}/releases/latest");
        let final_url = self
            .http
            .final_url(&url)
            .await
            .map_err(|error| format!("{repository}: {error}"))?;
        tag_from_release_url(&final_url)
            .ok_or_else(|| format!("{repository}: cannot derive the latest tag from {final_url}"))
    }

    /// Lists the assets of one release from the expanded assets fragment.
    ///
    /// The fragment is the HTML GitHub renders on the release page; fetching it
    /// does not consume the anonymous API quota.
    async fn release_assets(&self, repository: &str, tag: &str) -> Result<Vec<String>, String> {
        let url = format!("https://github.com/{repository}/releases/expanded_assets/{tag}");
        let html = self
            .http
            .get_text(&url, MAX_RELEASE_HTML)
            .await
            .map_err(|error| format!("{repository}: {error}"))?;
        let marker = format!("/releases/download/{tag}/");
        let mut names = Vec::new();
        let mut rest = html.as_str();
        while let Some(index) = rest.find(&marker) {
            let tail = &rest[index + marker.len()..];
            let end = tail.find('"').unwrap_or(tail.len());
            let name = &tail[..end];
            if !name.is_empty() && !names.iter().any(|existing| existing == name) {
                names.push(percent_decode(name));
            }
            rest = &tail[end..];
        }
        if names.is_empty() {
            return Err(format!(
                "{repository}: release {tag} has no downloadable assets"
            ));
        }
        Ok(names)
    }

    /// Resolves the newest asset for one policy component.
    async fn latest_component(
        &self,
        component: &GithubComponent,
    ) -> Result<ChannelComponent, String> {
        let tag = self.latest_tag(&component.repository).await?;
        let assets = self.release_assets(&component.repository, &tag).await?;
        let name = assets
            .into_iter()
            .find(|name| component.matches(name))
            .ok_or_else(|| {
                format!(
                    "{}: no release asset matches the policy in {}",
                    component.id, component.repository
                )
            })?;
        let url = format!(
            "https://github.com/{}/releases/download/{}/{}",
            component.repository, tag, name
        );
        let version = asset_version(&component.id, &tag, &name)?;
        let sha256 = self.upstream_digest(component, &tag, &name).await?;
        Ok(ChannelComponent {
            version,
            name,
            url,
            sha256,
        })
    }

    /// Reads the checksum file a release publishes, when it publishes one.
    ///
    /// Python archives are covered by `SHA256SUMS`; Deno publishes a sidecar
    /// `.sha256sum` per asset. Other channels do not publish digests, so the
    /// manifest records the digest computed after the download.
    async fn upstream_digest(
        &self,
        component: &GithubComponent,
        tag: &str,
        asset: &str,
    ) -> Result<Option<String>, String> {
        let candidates: Vec<String> = match component.id.as_str() {
            "python" => vec!["SHA256SUMS".to_string()],
            "deno" => vec![format!("{asset}.sha256sum")],
            _ => Vec::new(),
        };
        for candidate in candidates {
            let url = format!(
                "https://github.com/{}/releases/download/{}/{}",
                component.repository, tag, candidate
            );
            if let Ok(text) = self.http.get_text(&url, MAX_CHECKSUM_BYTES).await {
                if let Some(hash) = checksum_for(&text, asset) {
                    return Ok(Some(hash));
                }
            }
        }
        Ok(None)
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

/// Content fingerprint over every artifact digest.
///
/// Two resolutions of the same upstream content produce the same set id, so an
/// unchanged toolchain is installed once and referenced by later jobs.
fn fingerprint(components: &[ManifestComponent], packages: &[ManifestPythonPackage]) -> String {
    let mut source = String::new();
    for component in components {
        source.push_str(&format!(
            "{}|{}|{}\n",
            component.id, component.version, component.sha256
        ));
    }
    for package in packages {
        source.push_str(&format!(
            "{}|{}|{}\n",
            package.id, package.version, package.sha256
        ));
    }
    let digest = Sha256::digest(source.as_bytes());
    hex::encode(digest)[..12].to_string()
}

/// Extracts the version a release asset carries.
///
/// The version is what the health check, the update comparison and the set id
/// use; it is derived from upstream metadata, never from a local table.
fn asset_version(component_id: &str, tag: &str, asset: &str) -> Result<String, String> {
    let version = match component_id {
        "python" => asset
            .strip_prefix("cpython-")
            .and_then(|rest| rest.split('+').next())
            .unwrap_or_default()
            .to_string(),
        "deno" => tag.trim_start_matches('v').to_string(),
        "aria2c" => tag
            .split(|character: char| !character.is_ascii_digit() && character != '.')
            .find(|token| token.contains('.'))
            .unwrap_or_default()
            .to_string(),
        _ => tag.to_string(),
    };
    if version.is_empty() {
        return Err(format!(
            "{component_id}: cannot derive a version from `{tag}` / `{asset}`"
        ));
    }
    Ok(version)
}

/// Extracts the tag from a `releases/tag/{tag}` URL.
fn tag_from_release_url(url: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let rest = url.split(marker).nth(1)?;
    let tag = rest.split(['?', '#']).next()?.trim_end_matches('/');
    if tag.is_empty() {
        None
    } else {
        Some(percent_decode(tag))
    }
}

/// Decodes percent escapes in an asset name or tag.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                result.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        result.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&result).to_string()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Finds the SHA-256 of `asset` in a checksum file.
///
/// Both `SHA256SUMS` and sidecar `.sha256sum` files use `<hash>  <name>` lines;
/// the name may carry a leading `*` for binary mode.
fn checksum_for(text: &str, asset: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.strip_prefix('*').unwrap_or(name);
        if name != asset {
            continue;
        }
        if hash.len() == 64 && hash.chars().all(|character| character.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Reads the package name and version from a wheel's metadata.
///
/// A wheel always contains one `*.dist-info/METADATA` entry. Reading it is
/// authoritative: the file name alone is ambiguous because the distribution
/// part may contain underscores.
fn wheel_metadata(path: &Path) -> Result<(String, String), String> {
    use std::io::Read;

    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        if !entry.name().ends_with(".dist-info/METADATA") {
            continue;
        }
        let mut text = String::new();
        entry
            .read_to_string(&mut text)
            .map_err(|error| error.to_string())?;
        let mut name = None;
        let mut version = None;
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("Name: ") {
                name = Some(value.trim().to_string());
            }
            if let Some(value) = line.strip_prefix("Version: ") {
                version = Some(value.trim().to_string());
            }
            if name.is_some() && version.is_some() {
                break;
            }
        }
        return match (name, version) {
            (Some(name), Some(version)) if !name.is_empty() && !version.is_empty() => {
                Ok((name, version))
            }
            _ => Err(format!(
                "{}: wheel metadata has no name or version",
                path.display()
            )),
        };
    }
    Err(format!(
        "{}: wheel metadata entry was not found",
        path.display()
    ))
}

fn kind_for(file: &str) -> Result<ComponentKind, String> {
    if file.ends_with(".tar.gz") || file.ends_with(".tgz") {
        return Ok(ComponentKind::TarGz);
    }
    if file.ends_with(".zip") {
        return Ok(ComponentKind::Zip);
    }
    Err(format!("unsupported archive type: {file}"))
}

/// Moves the directory that contains `executable` to the component root.
///
/// Upstream archives wrap their payload in a versioned directory and FFmpeg
/// keeps its binaries in `bin`. The installer always wants the executable and
/// its sibling libraries at the component root, because the resolver computes
/// every path from there.
fn normalize_component(dir: &Path, executable: &str) -> Result<(), String> {
    if dir.join(executable).is_file() {
        return Ok(());
    }
    let found = find_executable(dir, executable, 0)
        .ok_or_else(|| format!("executable `{executable}` was not found in the archive"))?;
    let parent = found
        .parent()
        .ok_or_else(|| "executable has no parent directory".to_string())?
        .to_path_buf();
    if parent == dir {
        return Ok(());
    }
    let entries: Vec<PathBuf> = std::fs::read_dir(&parent)
        .map_err(|error| error.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    for path in entries {
        let Some(name) = path.file_name() else {
            continue;
        };
        let target = dir.join(name);
        if target.exists() {
            continue;
        }
        std::fs::rename(&path, &target).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn find_executable(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth > 8 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if path.file_name().and_then(|value| value.to_str()) == Some(name) {
                return Some(path);
            }
        } else if path.is_dir() {
            directories.push(path);
        }
    }
    for directory in directories {
        if let Some(found) = find_executable(&directory, name, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// Hashes a file without loading it into memory.
///
/// Component archives can be large, so the digest is computed in fixed chunks.
async fn file_sha256(path: &Path) -> Result<String, String> {
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

async fn verify_file(path: &Path, expected_hex: &str) -> Result<(), String> {
    let actual = file_sha256(path).await?;
    if actual.eq_ignore_ascii_case(expected_hex) {
        Ok(())
    } else {
        Err(format!(
            "digest mismatch: expected {expected_hex}, got {actual}"
        ))
    }
}
