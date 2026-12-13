//! Watermelon core daemon.
//!
//! The daemon owns the database, the queue and the engines. It listens on a
//! named pipe derived from the data directory and serves every client. It can
//! run headless without the desktop application.

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use watermelon_application::Finalizer;
use watermelon_core::{
    api::ApiService, context::CoreContext, events::DomainEventBus, services, EngineRegistry,
    NetworkService, ProbeService, ProgressCache, Scheduler, UpdateService,
};
use watermelon_domain::EngineId;
use watermelon_engine_fake::FakeEngine;
use watermelon_engine_ytdlp::YtDlpEngine;
use watermelon_infrastructure::{
    paths, Database, JsonlLogger, KeyringSecretStore, NetworkState, ReqwestHttpClient, SqliteStore,
    StdFileSystem, SystemClock,
};
use watermelon_ipc::{pipe_name, CoreEventBus, IpcServer};
use watermelon_platform::{
    version_string, DpapiCookieVault, InstanceLock, TemporaryCookieFiles, WindowsProcessRunner,
};
use watermelon_ports::{EventBus, Logger, SettingsStore};
use watermelon_toolchain::{InstallProgress, ProgressSink, ToolchainManager};

#[derive(Parser, Debug)]
#[command(name = "watermelon-daemon", about = "Watermelon core daemon")]
struct Arguments {
    /// Overrides the application data directory.
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// Runs with the simulation engine instead of yt-dlp.
    #[arg(long, default_value_t = false)]
    simulate: bool,

    /// Resolves and installs the newest toolchain, then exits.
    #[arg(long, default_value_t = false)]
    install_toolchain: bool,
}

#[tokio::main]
async fn main() {
    let arguments = Arguments::parse();
    if let Err(error) = run(arguments).await {
        eprintln!("watermelon-daemon: {error}");
        std::process::exit(1);
    }
}

async fn run(arguments: Arguments) -> Result<(), String> {
    let data_dir = arguments.data_dir.clone().unwrap_or_else(paths::data_dir);
    std::fs::create_dir_all(&data_dir).map_err(|error| error.to_string())?;

    let lock_path = data_dir.join("core.lock");
    let lock = InstanceLock::acquire(&lock_path)
        .map_err(|error| format!("cannot acquire instance lock: {error}"))?;
    if lock.is_none() {
        return Err("another core instance is already running for this data directory".to_string());
    }
    let _lock = lock;

    let logger =
        Arc::new(JsonlLogger::new(data_dir.join("logs")).map_err(|error| error.to_string())?);
    logger.log(watermelon_ports::LogEntry::new(
        watermelon_ports::LogLevel::Info,
        "daemon",
        "core starting",
    ));

    let database_path = data_dir.join("watermelon.db");
    let database = Arc::new(Database::open(&database_path).map_err(|error| error.to_string())?);
    let store = Arc::new(SqliteStore::new(database));

    // The settings cache is created before the HTTP client: the client reads
    // the proxy configuration from it and rebuilds itself when it changes.
    let initial_settings = store.load().await.map_err(|error| error.to_string())?;
    let settings_cache = Arc::new(tokio::sync::RwLock::new(initial_settings));
    let secrets = Arc::new(KeyringSecretStore::new());
    let cookie_vault = Arc::new(DpapiCookieVault::new(
        data_dir.join("network").join("cookies"),
    ));
    let network_state = Arc::new(NetworkState::new(
        settings_cache.clone(),
        secrets.clone(),
        cookie_vault.clone(),
    ));
    let http =
        Arc::new(ReqwestHttpClient::new(network_state.clone()).map_err(|error| error.to_string())?);
    let process = Arc::new(WindowsProcessRunner);
    let fs = Arc::new(StdFileSystem);
    let clock = Arc::new(SystemClock);

    let ipc_bus = Arc::new(CoreEventBus::new());
    let progress = Arc::new(ProgressCache::new());
    let domain_bus = Arc::new(DomainEventBus::new(ipc_bus.clone(), progress.clone()));

    let mut engines = EngineRegistry::new();
    engines.register(Arc::new(YtDlpEngine::new()));
    engines.register(Arc::new(FakeEngine::new()));
    if arguments.simulate {
        engines.set_default(EngineId::new("fake"));
    }
    let engines = Arc::new(engines);

    let toolchain = Arc::new(ToolchainManager::new(
        &data_dir,
        http.clone(),
        process.clone(),
        logger.clone(),
    ));

    let finalizer = Arc::new(Finalizer::new(
        fs.clone(),
        store.clone(),
        store.clone(),
        logger.clone(),
        clock.clone(),
    ));

    let network = Arc::new(NetworkService::new(
        settings_cache.clone(),
        store.clone(),
        secrets.clone(),
        cookie_vault,
        store.clone(),
        Arc::new(TemporaryCookieFiles::new(
            data_dir.join("network").join("tmp"),
        )),
        http.clone(),
        logger.clone(),
        network_state.clone(),
    ));

    let context = Arc::new(CoreContext {
        data_dir: data_dir.clone(),
        os: version_string(),
        settings: store.clone(),
        settings_cache,
        fs,
        http: http.clone(),
        process: process.clone(),
        logger: logger.clone(),
        clock,
        secrets,
        shell: Arc::new(watermelon_platform::WindowsShell),
        events: domain_bus.clone(),
        engines,
        toolchain,
        toolchain_state: Arc::new(tokio::sync::RwLock::new(None)),
        toolchain_install: tokio::sync::Mutex::new(()),
        network,
        finalizer,
        progress: progress.clone(),
        store: store.clone(),
        tasks: store.clone(),
        library: store.clone(),
        profiles: store.clone(),
        output_roots: store.clone(),
        toolchain_store: store.clone(),
        finalize_store: store.clone(),
    });

    services::ensure_defaults(&context).await?;
    services::load_active_toolchain(&context).await?;
    services::recover_interrupted(&context).await?;

    if arguments.install_toolchain {
        let sink: ProgressSink = Arc::new(print_install_progress);
        services::install_toolchain(&context, sink)
            .await
            .map_err(|error| format!("toolchain install failed: {error}"))?;
        return Ok(());
    }

    let cancel = CancellationToken::new();
    let scheduler = Scheduler::new(context.clone(), cancel.clone());
    let scheduler_tx = scheduler.sender();

    let probes = Arc::new(ProbeService::new(context.clone()));
    let updates = Arc::new(UpdateService::new(http, logger.clone(), data_dir.clone()));

    let api = Arc::new(ApiService::new(
        context.clone(),
        scheduler_tx,
        probes.clone(),
        ipc_bus.clone(),
        updates,
        cancel.clone(),
    ));

    let name = pipe_name(&data_dir);
    logger.log(
        watermelon_ports::LogEntry::new(
            watermelon_ports::LogLevel::Info,
            "daemon",
            "ipc pipe ready",
        )
        .field("pipe", name.clone()),
    );

    let server = IpcServer::new(name, api, ipc_bus.clone(), {
        let logger = logger.clone();
        std::sync::Arc::new(move |connected: bool| {
            logger.log(watermelon_ports::LogEntry::new(
                watermelon_ports::LogLevel::Info,
                "ipc",
                if connected {
                    "client connected"
                } else {
                    "client disconnected"
                },
            ));
        })
    });
    let server_cancel = cancel.clone();
    let server_task = tokio::spawn(async move { server.run(server_cancel).await });

    let scheduler_task = tokio::spawn(async move { scheduler.run().await });

    let settings = context.settings_snapshot().await;
    if settings.check_toolchain_on_start {
        let updates_context = context.clone();
        let updates_bus = domain_bus.clone();
        tokio::spawn(async move {
            match services::check_toolchain_update(&updates_context).await {
                Ok(Some(changed)) => {
                    updates_bus.publish(watermelon_ports::CoreEvent::Warning(
                        watermelon_ports::CoreWarning {
                            code: "toolchain.update_available".to_string(),
                            message: format!(
                                "a newer toolchain is available: {}",
                                changed.join(", ")
                            ),
                        },
                    ));
                }
                Ok(None) => {}
                Err(error) => {
                    updates_context.logger.log(
                        watermelon_ports::LogEntry::new(
                            watermelon_ports::LogLevel::Debug,
                            "toolchain",
                            "toolchain update check failed",
                        )
                        .field("error", error),
                    );
                }
            }
        });
    }
    if settings.check_updates_on_start {
        let updates_context = context.clone();
        let updates_bus = domain_bus.clone();
        tokio::spawn(async move {
            let settings = updates_context.settings_snapshot().await;
            let service = UpdateService::new(
                updates_context.http.clone(),
                updates_context.logger.clone(),
                updates_context.data_dir.clone(),
            );
            if let Ok(info) = service.info(&settings.update_manifest_url).await {
                if info.available {
                    updates_bus.publish(watermelon_ports::CoreEvent::Warning(
                        watermelon_ports::CoreWarning {
                            code: "update.available".to_string(),
                            message: format!("version {} is available", info.available_version),
                        },
                    ));
                }
            }
        });
    }

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            logger.log(watermelon_ports::LogEntry::new(
                watermelon_ports::LogLevel::Info,
                "daemon",
                "shutdown requested",
            ));
        }
        _ = cancel.cancelled() => {}
        result = server_task => {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(format!("ipc server failed: {error}")),
                Err(error) => return Err(format!("ipc server task failed: {error}")),
            }
        }
    }

    cancel.cancel();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), scheduler_task).await;

    domain_bus.publish(watermelon_ports::CoreEvent::ShuttingDown);
    logger.log(watermelon_ports::LogEntry::new(
        watermelon_ports::LogLevel::Info,
        "daemon",
        "core stopped",
    ));
    let _ = mpsc::channel::<()>(1);

    Ok(())
}

/// Prints one machine readable progress line for the installer.
///
/// The installer parses `WM_TOOLCHAIN|stage|component|downloaded|total` and
/// renders it as a progress bar. Keeping the format here means the installer
/// does not need to know anything about the resolution steps.
fn print_install_progress(progress: InstallProgress) {
    let (stage, component, downloaded, total) = match progress {
        InstallProgress::Resolving => ("resolving", String::new(), 0, 0),
        InstallProgress::DownloadingComponent {
            component,
            downloaded,
            total,
        } => ("downloading", component, downloaded, total),
        InstallProgress::Extracting { component } => ("extracting", component, 0, 0),
        InstallProgress::CreatingVenv => ("venv", String::new(), 0, 0),
        InstallProgress::InstallingPackages => ("packages", String::new(), 0, 0),
        InstallProgress::HealthChecking => ("health", String::new(), 0, 0),
        InstallProgress::Completed { set_id } => ("completed", set_id, 0, 0),
    };
    println!("WM_TOOLCHAIN|{stage}|{component}|{downloaded}|{total}");
}
