//! Watermelon core daemon.
//!
//! The daemon owns the database, the queue and the engines. It listens on a
//! named pipe derived from the data directory and serves every client. It can
//! run headless without the desktop application.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Parser;
use tokio_util::sync::CancellationToken;
use watermelon_application::Finalizer;
use watermelon_core::{
    api::ApiService,
    context::CoreContext,
    events::DomainEventBus,
    maintenance,
    preview::{PreviewCache, PreviewService},
    services, EngineRegistry, NetworkService, ProbeService, ProgressCache, Scheduler,
    UpdateCoordinator,
};
use watermelon_domain::{EngineId, JobState};
use watermelon_engine_fake::FakeEngine;
use watermelon_engine_ytdlp::YtDlpEngine;
use watermelon_infrastructure::{
    paths, Database, JsonlLogger, KeyringSecretStore, NetworkState, ReqwestHttpClient, SqliteStore,
    StdFileSystem, SystemClock,
};
use watermelon_ipc::{pipe_name, ConnectionRegistry, CoreEventBus, IpcServer};
use watermelon_platform::{
    application_directory, installer_running, version_string, DpapiCookieVault, InstanceLock,
    TemporaryCookieFiles, WindowsProcessRunner,
};
use watermelon_ports::{JobStore, LogEntry, LogLevel, Logger, SettingsStore};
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
    // A silent update replaces the binaries under this process. The installer
    // holds the application directory lock for the whole replacement, so a
    // core started from those binaries leaves before it opens the database or
    // the pipe: it would otherwise keep the daemon binary busy while Setup
    // needs to replace it. The toolchain step runs under the same lock and is
    // the one invocation the installer starts itself.
    if !arguments.install_toolchain
        && application_directory().is_some_and(|directory| installer_running(&directory))
    {
        return Ok(());
    }

    let data_dir = arguments.data_dir.clone().unwrap_or_else(paths::data_dir);
    std::fs::create_dir_all(&data_dir).map_err(|error| error.to_string())?;
    let data_dir = std::path::absolute(&data_dir).unwrap_or(data_dir);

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
    let settings_write = Arc::new(tokio::sync::Mutex::new(()));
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
    let connections = Arc::new(ConnectionRegistry::new());
    let progress = Arc::new(ProgressCache::new());
    let preview_cache = Arc::new(PreviewCache::new(data_dir.join("previews")));
    let domain_bus = Arc::new(DomainEventBus::new(
        ipc_bus.clone(),
        progress.clone(),
        preview_cache.clone(),
    ));

    let mut engines = EngineRegistry::new();
    engines.register(Arc::new(YtDlpEngine::new()));
    // The simulation engine writes placeholder files. It must never be a
    // fallback for a real download: without a toolchain the core has to report
    // that the tools are missing, not produce a fake artifact.
    if arguments.simulate {
        engines.register(Arc::new(FakeEngine::new()));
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
        settings_write.clone(),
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

    let previews = Arc::new(PreviewService::new(
        preview_cache,
        http.clone(),
        store.clone(),
        domain_bus.clone(),
        logger.clone(),
    ));

    let context = Arc::new(CoreContext {
        data_dir: data_dir.clone(),
        os: version_string(),
        settings: store.clone(),
        settings_cache,
        settings_write,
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
        previews,
        store: store.clone(),
        tasks: store.clone(),
        library: store.clone(),
        profiles: store.clone(),
        output_roots: store.clone(),
        toolchain_store: store.clone(),
        finalize_store: store.clone(),
    });

    services::ensure_defaults(&context).await?;
    services::ensure_previews(&context).await?;
    services::load_active_toolchain(&context).await?;
    services::recover_interrupted(&context).await?;
    services::seed_progress(&context).await?;

    if arguments.install_toolchain {
        let sink: ProgressSink = Arc::new(print_install_progress);
        services::install_toolchain(&context, sink, CancellationToken::new())
            .await
            .map_err(|error| format!("toolchain install failed: {error}"))?;
        return Ok(());
    }

    let cancel = CancellationToken::new();
    let scheduler = Scheduler::new(context.clone(), cancel.clone());
    let scheduler_tx = scheduler.sender();

    let probes = Arc::new(ProbeService::new(context.clone()));
    let restart = watermelon_core::read_restart_marker(&data_dir);
    let updates = UpdateCoordinator::new(
        context.clone(),
        scheduler_tx.clone(),
        cancel.clone(),
        restart,
    );

    let api = Arc::new(ApiService::new(
        context.clone(),
        scheduler_tx.clone(),
        probes.clone(),
        ipc_bus.clone(),
        updates.clone(),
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

    let server = IpcServer::new(name, api, ipc_bus.clone(), connections.clone(), {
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

    // A desktop that crashes or is killed never sends a shutdown request. The
    // watchdog owns that case: it stops the core once nothing is connected and
    // no job is running, so no orphan process keeps the database lock.
    let watchdog = {
        let connections = connections.clone();
        let store = store.clone();
        let cancel = cancel.clone();
        let logger = logger.clone();
        tokio::spawn(async move {
            stop_when_idle(connections, store, cancel, logger).await;
        })
    };

    if !arguments.simulate {
        maintenance::spawn(cancel.clone(), updates.clone());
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
    // The watchdog observes the same cancellation and returns on its own; the
    // timeout only guards against a task that cannot observe it.
    let _ = tokio::time::timeout(Duration::from_secs(5), watchdog).await;

    // The installer must not start while the core still owns its files. The
    // coordinator hands it over right before the shutdown, and this is the
    // first point where the scheduler, the IPC server and the database are
    // released.
    if let Some(installer) = updates.take_installer().await {
        logger.log(
            LogEntry::new(LogLevel::Info, "daemon", "starting installer")
                .field("path", installer.to_string_lossy().to_string()),
        );
        let started = std::process::Command::new(&installer)
            .arg("/VERYSILENT")
            .arg("/SUPPRESSMSGBOXES")
            .arg("/NORESTART")
            .arg("/FORCECLOSEAPPLICATIONS")
            .spawn();
        if let Err(error) = started {
            logger.log(
                LogEntry::new(LogLevel::Error, "daemon", "installer start failed")
                    .field("error", error.to_string()),
            );
        }
    }

    logger.log(watermelon_ports::LogEntry::new(
        watermelon_ports::LogLevel::Info,
        "daemon",
        "core stopped",
    ));

    Ok(())
}

/// Stops the core when no client is connected and no job is running.
///
/// The desktop stops the core explicitly when the user quits. This loop covers
/// the other exits: a crash, a kill from Task Manager or a client that died
/// during the handshake. Without it the daemon would stay alive with no one to
/// serve, holding the database lock and the named pipe.
///
/// The startup grace covers the moment between process start and the first
/// client handshake. The idle grace makes sure a short disconnect during a
/// reconnect does not stop a core that is about to be used again.
async fn stop_when_idle(
    connections: Arc<ConnectionRegistry>,
    store: Arc<SqliteStore>,
    cancel: CancellationToken,
    logger: Arc<JsonlLogger>,
) {
    const TICK: Duration = Duration::from_secs(15);
    const STARTUP_GRACE: Duration = Duration::from_secs(60);
    const IDLE_GRACE: Duration = Duration::from_secs(60);

    let started = Instant::now();
    let mut idle_since: Option<Instant> = None;
    let mut store_errors = 0u32;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(TICK) => {}
        }
        if started.elapsed() < STARTUP_GRACE {
            idle_since = None;
            continue;
        }
        let busy = match store.list_jobs(1000).await {
            Ok(jobs) => {
                store_errors = 0;
                jobs.iter().any(|job| job_keeps_core_alive(job.state))
            }
            // A store that cannot answer must not stop a core that may still
            // be serving work. The first few failures are treated as busy; a
            // store that stays broken must not keep the process alive forever.
            Err(_) => {
                store_errors += 1;
                store_errors < 5
            }
        };
        if busy || connections.count() > 0 {
            idle_since = None;
            continue;
        }
        let since = *idle_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= IDLE_GRACE {
            logger.log(LogEntry::new(
                LogLevel::Info,
                "daemon",
                "core stopped after idle",
            ));
            cancel.cancel();
            return;
        }
    }
}

/// True when a job still needs the core to stay alive.
///
/// A paused or interrupted job has no running process: the user resumes it
/// explicitly. Keeping the core alive for such a job would make a quit from the
/// tray wait for a job that is not going to move.
fn job_keeps_core_alive(state: JobState) -> bool {
    matches!(state, JobState::Queued | JobState::Running)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_moving_jobs_keep_the_core_alive() {
        assert!(job_keeps_core_alive(JobState::Queued));
        assert!(job_keeps_core_alive(JobState::Running));
        assert!(!job_keeps_core_alive(JobState::Paused));
        assert!(!job_keeps_core_alive(JobState::Interrupted));
        assert!(!job_keeps_core_alive(JobState::Completed));
    }
}
