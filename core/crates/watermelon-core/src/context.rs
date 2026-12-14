//! Shared core context.
//!
//! One struct holds every dependency so services do not grow constructor
//! parameters. All fields are cheap to clone.

use std::path::PathBuf;
use std::sync::Arc;

use watermelon_application::Finalizer;
use watermelon_domain::{AppSettings, CapabilitySet, EngineId};
use watermelon_engine_api::{EngineContext, ResolvedNetwork, ToolchainPaths};
use watermelon_ports::{
    Clock, EventBus, FileSystem, HttpClient, Logger, ProcessRunner, SecretStore, SettingsStore,
    Shell, StoreError,
};
use watermelon_toolchain::ToolchainManager;

use crate::engine_registry::EngineRegistry;
use crate::network::NetworkService;
use crate::preview::PreviewService;
use crate::progress::ProgressCache;

/// Why an engine context could not be built.
#[derive(Debug, Clone)]
pub enum EngineContextError {
    /// No active toolchain is installed.
    MissingToolchain,
    /// The network configuration could not be resolved.
    Network(String),
}

impl std::fmt::Display for EngineContextError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingToolchain => formatter.write_str("toolchain.not_ready"),
            Self::Network(message) => formatter.write_str(message),
        }
    }
}

#[derive(Clone)]
pub struct ToolchainState {
    pub set_id: String,
    pub paths: ToolchainPaths,
    pub capabilities: CapabilitySet,
}

pub struct CoreContext {
    pub data_dir: PathBuf,
    /// Operating system name and build, reported by the host.
    pub os: String,
    pub settings: Arc<dyn SettingsStore>,
    pub settings_cache: Arc<tokio::sync::RwLock<AppSettings>>,
    /// Serializes read-modify-write passes over the stored settings.
    pub settings_write: Arc<tokio::sync::Mutex<()>>,
    pub fs: Arc<dyn FileSystem>,
    pub http: Arc<dyn HttpClient>,
    pub process: Arc<dyn ProcessRunner>,
    pub logger: Arc<dyn Logger>,
    pub clock: Arc<dyn Clock>,
    pub secrets: Arc<dyn SecretStore>,
    pub shell: Arc<dyn Shell>,
    pub events: Arc<dyn EventBus>,
    pub engines: Arc<EngineRegistry>,
    pub toolchain: Arc<ToolchainManager>,
    pub toolchain_state: Arc<tokio::sync::RwLock<Option<ToolchainState>>>,
    /// Serializes installation and activation so two requests cannot resolve
    /// into the same scratch directory or activate different sets at once.
    pub toolchain_install: tokio::sync::Mutex<()>,
    pub network: Arc<NetworkService>,
    pub finalizer: Arc<Finalizer>,
    pub progress: Arc<ProgressCache>,
    pub previews: Arc<PreviewService>,
    pub store: Arc<dyn watermelon_ports::JobStore>,
    pub tasks: Arc<dyn watermelon_ports::TaskStore>,
    pub library: Arc<dyn watermelon_ports::LibraryStore>,
    pub profiles: Arc<dyn watermelon_ports::ProfileStore>,
    pub output_roots: Arc<dyn watermelon_ports::OutputRootStore>,
    pub toolchain_store: Arc<dyn watermelon_ports::ToolchainStore>,
    pub finalize_store: Arc<dyn watermelon_ports::FinalizeStore>,
}

impl CoreContext {
    pub async fn settings_snapshot(&self) -> AppSettings {
        self.settings_cache.read().await.clone()
    }

    pub async fn reload_settings(&self) -> Result<AppSettings, StoreError> {
        let settings = self.settings.load().await?;
        *self.settings_cache.write().await = settings.clone();
        Ok(settings)
    }

    pub async fn active_toolchain(&self) -> Option<ToolchainState> {
        let guard = self.toolchain_state.read().await;
        guard.as_ref().map(|state| ToolchainState {
            set_id: state.set_id.clone(),
            paths: state.paths.clone(),
            capabilities: state.capabilities.clone(),
        })
    }

    /// Execution context built from a resolved toolchain state.
    fn context_for_state(
        &self,
        state: &ToolchainState,
        cancel: tokio_util::sync::CancellationToken,
    ) -> EngineContext {
        EngineContext {
            paths: state.paths.clone(),
            capabilities: state.capabilities.clone(),
            process: self.process.clone(),
            fs: self.fs.clone(),
            cancel,
            data_dir: self.data_dir.clone(),
            network: ResolvedNetwork::default(),
            cookies: None,
        }
    }

    /// Context used by an engine that declares no required capabilities.
    fn simulation_context(&self, cancel: tokio_util::sync::CancellationToken) -> EngineContext {
        EngineContext {
            paths: ToolchainPaths {
                set_id: "simulation".to_string(),
                python: PathBuf::new(),
                venv_python: PathBuf::new(),
                ffmpeg: PathBuf::new(),
                ffprobe: PathBuf::new(),
                ffmpeg_dir: PathBuf::new(),
                deno: None,
                aria2c: None,
                bin_dirs: Vec::new(),
            },
            capabilities: CapabilitySet::new(),
            process: self.process.clone(),
            fs: self.fs.clone(),
            cancel,
            data_dir: self.data_dir.clone(),
            network: ResolvedNetwork::default(),
            cookies: None,
        }
    }

    /// Execution context for a specific engine and toolchain set.
    ///
    /// A job keeps the set it was created with, so a toolchain update never
    /// changes the tools an existing job runs on. An engine that declares no
    /// required capabilities (for example the simulation engine) runs without an
    /// installed toolchain; every other engine returns `None` when the set is
    /// missing.
    pub fn engine_context_for_state(
        &self,
        engine_id: &EngineId,
        state: Option<&ToolchainState>,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Option<EngineContext> {
        if let Some(state) = state {
            return Some(self.context_for_state(state, cancel));
        }
        let engine = self.engines.get(engine_id)?;
        if !engine.descriptor().required_capabilities.is_empty() {
            return None;
        }
        Some(self.simulation_context(cancel))
    }

    /// Execution context for a specific engine on the active toolchain.
    pub async fn engine_context_for(
        &self,
        engine_id: &EngineId,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Option<EngineContext> {
        let state = self.active_toolchain().await;
        self.engine_context_for_state(engine_id, state.as_ref(), cancel)
    }

    /// Engine context for a specific toolchain set with the network attached.
    pub async fn engine_context_with_network_for(
        &self,
        engine_id: &EngineId,
        state: Option<&ToolchainState>,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<EngineContext, EngineContextError> {
        let mut context = self
            .engine_context_for_state(engine_id, state, cancel)
            .ok_or(EngineContextError::MissingToolchain)?;
        context.network = self
            .network
            .resolve()
            .await
            .map_err(EngineContextError::Network)?;
        context.cookies = self
            .network
            .materialize()
            .await
            .map_err(EngineContextError::Network)?;
        Ok(context)
    }
}
