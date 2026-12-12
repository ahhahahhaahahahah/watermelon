//! Watermelon command line client.
//!
//! The CLI talks to a running core over the same typed channel as the desktop
//! application. It is a thin renderer: every operation is a request.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use watermelon_ipc::client::IpcClient;
use watermelon_ipc::pipe::pipe_name;
use watermelon_ipc::proto::{
    event, probe_event_dto, request, EmptyResponse, JobListRequest, LibraryRecentRequest,
    LogsTailRequest, ProbeRunRequest, Request, Response, SettingsGetRequest, SystemInfoRequest,
    TaskListRequest, ToolsActivateRequest, ToolsCheckRequest, ToolsInstallRequest,
    ToolsListRequest,
};

#[derive(Parser, Debug)]
#[command(name = "watermelon", about = "Watermelon command line client")]
struct Arguments {
    /// Data directory of the running core.
    #[arg(long)]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Prints core information.
    Info,
    /// Lists jobs.
    Jobs {
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Lists tasks of a job.
    Tasks {
        #[arg(long)]
        job: String,
        #[arg(long, default_value_t = 200)]
        limit: u32,
    },
    /// Lists recent library entries.
    Library {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Inspects a URL and prints the discovered items.
    Probe { url: String },
    /// Inspects a URL and queues everything it finds.
    Add { url: String },
    /// Prints the tail of the log.
    Logs {
        #[arg(long, default_value_t = 100)]
        lines: u32,
    },
    /// Prints the current settings.
    Settings,
    /// Lists installed toolchain sets.
    Tools,
    /// Installs a toolchain from a signed manifest.
    ToolsInstall {
        /// Manifest URL. The configured default is used when omitted.
        #[arg(long, default_value = "")]
        url: String,
    },
    /// Re-runs health checks for a toolchain set.
    ToolsCheck {
        #[arg(long)]
        set: String,
    },
    /// Activates a toolchain set.
    ToolsActivate {
        #[arg(long)]
        set: String,
    },
    /// Requests a graceful shutdown.
    Shutdown,
}

#[tokio::main]
async fn main() {
    let arguments = Arguments::parse();
    if let Err(error) = run(arguments).await {
        eprintln!("watermelon: {error}");
        std::process::exit(1);
    }
}

async fn run(arguments: Arguments) -> Result<(), String> {
    let data_dir = arguments.data_dir.unwrap_or_else(default_data_dir);
    let client = IpcClient::connect(&pipe_name(&data_dir))
        .await
        .map_err(|error| format!("cannot connect to the core: {error}"))?;

    match arguments.command {
        Command::Info => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::SystemInfo(SystemInfoRequest {})),
                },
            )
            .await?,
        )?,
        Command::Jobs { limit } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::JobsList(JobListRequest { limit })),
                },
            )
            .await?,
        )?,
        Command::Tasks { job, limit } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::TasksList(TaskListRequest {
                        job_id: job,
                        offset: 0,
                        limit,
                    })),
                },
            )
            .await?,
        )?,
        Command::Library { limit } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::LibraryRecent(LibraryRecentRequest { limit })),
                },
            )
            .await?,
        )?,
        Command::Probe { url } => {
            let probe_id = start_probe(&client, url).await?;
            wait_probe(&client, &probe_id).await?;
        }
        Command::Add { url } => {
            let probe_id = start_probe(&client, url).await?;
            wait_probe(&client, &probe_id).await?;
            let response = call(
                &client,
                Request {
                    kind: Some(request::Kind::JobsCreate(
                        watermelon_ipc::proto::JobCreateRequest {
                            request_id: uuid_like(),
                            probe_id,
                            profile_id: String::new(),
                            title: String::new(),
                            options: None,
                            selection: Vec::new(),
                        },
                    )),
                },
            )
            .await?;
            render(response)?;
        }
        Command::Logs { lines } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::LogsTail(LogsTailRequest { lines })),
                },
            )
            .await?,
        )?,
        Command::Settings => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::SettingsGet(SettingsGetRequest {})),
                },
            )
            .await?,
        )?,
        Command::Tools => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::ToolsList(ToolsListRequest {})),
                },
            )
            .await?,
        )?,
        Command::ToolsInstall { url } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::ToolsInstall(ToolsInstallRequest {
                        manifest_url: url,
                    })),
                },
            )
            .await?,
        )?,
        Command::ToolsCheck { set } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::ToolsCheck(ToolsCheckRequest { set_id: set })),
                },
            )
            .await?,
        )?,
        Command::ToolsActivate { set } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::ToolsActivate(ToolsActivateRequest {
                        set_id: set,
                    })),
                },
            )
            .await?,
        )?,
        Command::Shutdown => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::SystemShutdown(
                        watermelon_ipc::proto::SystemShutdownRequest { pause_active: true },
                    )),
                },
            )
            .await?,
        )?,
    }

    client.shutdown().await;
    Ok(())
}

async fn call(client: &IpcClient, request: Request) -> Result<Response, String> {
    client
        .call(request)
        .await
        .map_err(|error| error.to_string())
}

async fn start_probe(client: &IpcClient, url: String) -> Result<String, String> {
    let response = call(
        client,
        Request {
            kind: Some(request::Kind::ProbeRun(ProbeRunRequest {
                url,
                options: None,
            })),
        },
    )
    .await?;
    match response.kind {
        Some(watermelon_ipc::proto::response::Kind::ProbeStarted(started)) => Ok(started.probe_id),
        Some(watermelon_ipc::proto::response::Kind::Error(error)) => {
            Err(format!("{}: {}", error.code, error.message))
        }
        _ => Err("unexpected probe response".to_string()),
    }
}

async fn wait_probe(client: &IpcClient, probe_id: &str) -> Result<(), String> {
    let mut events = client.subscribe();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("probe timed out".to_string());
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Ok(event)) => {
                let Some(event::Kind::Probe(probe)) = event.kind else {
                    continue;
                };
                if probe.probe_id != probe_id {
                    continue;
                }
                match probe.kind {
                    Some(probe_event_dto::Kind::Item(item)) => {
                        if let Some(value) = item.item {
                            println!("{}  {}", value.index, value.title);
                        }
                    }
                    Some(probe_event_dto::Kind::Finished(finished)) => {
                        if let Some(error) = finished.error {
                            return Err(format!("{}: {}", error.code, error.message));
                        }
                        println!("total {}", finished.total);
                        return Ok(());
                    }
                    _ => {}
                }
            }
            Ok(Err(_)) => return Err("event stream closed".to_string()),
            Err(_) => return Err("probe timed out".to_string()),
        }
    }
}

fn render(response: Response) -> Result<(), String> {
    match response.kind {
        Some(watermelon_ipc::proto::response::Kind::Error(error)) => {
            Err(format!("{}: {}", error.code, error.message))
        }
        Some(watermelon_ipc::proto::response::Kind::SystemInfo(info)) => {
            println!("core      {}", info.core_version);
            println!("protocol  {}", info.protocol_version);
            println!("os        {}", info.os);
            println!("data      {}", info.data_dir);
            println!("database  {} bytes", info.database_size_bytes);
            println!("free disk {} bytes", info.free_disk_bytes);
            println!("active    {}", info.active_tasks);
            println!("pending   {}", info.pending_tasks);
            println!(
                "toolchain {}",
                if info.toolchain_ready {
                    "ready"
                } else {
                    "missing"
                }
            );
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Job(job)) => {
            println!("{}  {}  {}", job.id, job.state, job.title);
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Jobs(list)) => {
            for job in list.jobs {
                println!(
                    "{}  {:24}  {}/{}  {}",
                    job.id, job.state, job.completed_tasks, job.manifest_total, job.title
                );
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Tasks(list)) => {
            for task in list.tasks {
                println!("{}  {:12}  {}", task.id, task.state, task.title);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Library(list)) => {
            for entry in list.entries {
                println!("{}  {}  {}", entry.id, entry.title, entry.uploader);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Logs(logs)) => {
            for line in logs.lines {
                println!("{line}");
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Settings(settings)) => {
            println!("max_concurrent_tasks {}", settings.max_concurrent_tasks);
            println!("max_per_host         {}", settings.max_per_host);
            println!("materialize_window   {}", settings.materialize_window);
            println!("probe_max_items      {}", settings.probe_max_items);
            println!("theme                {}", settings.theme);
            println!("language             {}", settings.language);
            println!("notifications        {}", settings.notifications_enabled);
            println!("minimize_to_tray     {}", settings.minimize_to_tray);
            println!("autostart            {}", settings.autostart);
            println!("toolchain_manifest   {}", settings.toolchain_manifest_url);
            println!("update_manifest      {}", settings.update_manifest_url);
            println!("keep_toolchain_sets  {}", settings.keep_toolchain_sets);
            println!("log_retention_days   {}", settings.log_retention_days);
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Tools(list)) => {
            for set in list.sets {
                let marker = if set.active { "*" } else { " " };
                println!(
                    "{} {}  {}  {}",
                    marker,
                    set.set_id,
                    set.health,
                    set.capabilities.join(",")
                );
            }
            if !list.active_set_id.is_empty() {
                println!("active {}", list.active_set_id);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Empty(EmptyResponse {})) => {
            println!("ok");
            Ok(())
        }
        other => {
            println!("{other:?}");
            Ok(())
        }
    }
}

fn default_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Watermelon")
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}
