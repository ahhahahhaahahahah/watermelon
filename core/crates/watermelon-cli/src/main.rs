//! Watermelon command line client.
//!
//! The CLI talks to a running core over the same typed channel as the desktop
//! application. It is a thin renderer: every operation is a request.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use watermelon_domain::{ProxyEndpoint, Quality};
use watermelon_ipc::client::IpcClient;
use watermelon_ipc::pipe::pipe_name;
use watermelon_ipc::proto::{
    event, probe_event_dto, probe_run_request, request, response, CookieJarIdRequest,
    CookieSelectionPatch, CookiesCollectRequest, CookiesImportRequest, DiagnosticsExportRequest,
    DownloadOptionsDto, EmptyResponse, JobIdRequest, JobListRequest, LibraryRecentRequest,
    LogsTailRequest, NetworkProxyDto, NetworkProxyPatch, NetworkTestRequest, OutputRootGetRequest,
    OutputRootSetRequest, ProbeRunRequest, QuickDownloadRequest, Request, Response,
    SearchSourceDto, SettingsGetRequest, SettingsPatchRequest, SystemInfoRequest,
    SystemSnapshotRequest, TaskIdRequest, TaskListRequest, ToolsActivateRequest, ToolsCheckRequest,
    ToolsInstallRequest, ToolsListRequest, UpdateStatusRequest, UpdatesRunRequest,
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
    /// Lists the newest tasks across every job.
    TasksRecent {
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Pauses one task.
    TaskPause {
        #[arg(long)]
        task: String,
    },
    /// Returns one task to the queue.
    TaskResume {
        #[arg(long)]
        task: String,
    },
    /// Removes one task and its partial files.
    TaskRemove {
        #[arg(long)]
        task: String,
    },
    /// Removes a job and its partial files.
    Remove {
        #[arg(long)]
        job: String,
    },
    /// Prints the choices a new job accepts.
    Catalog,
    /// Lists recent library entries.
    Library {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Inspects a URL and prints the discovered items.
    Probe { url: String },
    /// Searches a site and prints the discovered items.
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Inspects a URL and queues everything it finds.
    Add {
        url: String,
        /// `best`, `audio`, or a height such as `1080p`.
        #[arg(long, default_value = "best")]
        quality: String,
        /// Audio format used when quality is `audio`.
        #[arg(long, default_value = "mp3")]
        audio_format: String,
        /// Removes paid promotion segments with SponsorBlock.
        #[arg(long)]
        no_ads: bool,
    },
    /// Downloads a URL with the default quality through the core.
    Download {
        url: String,
        /// Reuses the idempotency key of a previous request.
        #[arg(long)]
        request_id: Option<String>,
    },
    /// Prints the active output folder.
    Output,
    /// Selects the active output folder.
    OutputSet {
        #[arg(long)]
        path: String,
    },
    /// Prints the tail of the log.
    Logs {
        #[arg(long, default_value_t = 100)]
        lines: u32,
    },
    /// Prints the current settings.
    Settings,
    /// Updates individual settings.
    SettingsSet {
        #[arg(long)]
        theme: Option<String>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long)]
        autostart: Option<bool>,
        /// Caps the height of a quick download.
        #[arg(long)]
        quick_cap: Option<bool>,
        /// Height cap applied while the cap is enabled.
        #[arg(long)]
        quick_height: Option<u32>,
        /// Removes paid promotion from quick downloads.
        #[arg(long)]
        quick_no_ads: Option<bool>,
        /// Extracts the audio track instead of the video stream.
        #[arg(long)]
        quick_audio: Option<bool>,
        /// Audio container used when the audio track is extracted.
        #[arg(long)]
        quick_audio_format: Option<String>,
    },
    /// Prints the current update status.
    UpdateCheck,
    /// Checks for updates and installs everything that is found.
    Update,
    /// Prints the diagnostics payload.
    Diagnostics,
    /// Lists installed toolchain sets.
    Tools,
    /// Installs the newest toolchain resolved from the upstream channels.
    ToolsInstall,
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
    /// Lists cookie jars.
    Cookies,
    /// Collects cookies from a browser profile.
    CookiesCollect {
        #[arg(long)]
        browser: String,
        #[arg(long, default_value = "")]
        profile: String,
    },
    /// Imports a Netscape cookie file.
    CookiesImport {
        #[arg(long)]
        path: String,
    },
    /// Deletes a cookie jar.
    CookiesDelete {
        #[arg(long)]
        jar: String,
    },
    /// Tests the proxy configuration.
    NetworkTest {
        #[arg(long, default_value = "")]
        proxy: String,
        #[arg(long, default_value = "")]
        password: String,
    },
    /// Updates the network configuration.
    NetworkSet {
        /// Proxy URL, for example `socks5h://user:password@127.0.0.1:1080`.
        #[arg(long, default_value = "")]
        proxy: String,
        /// Disables the proxy.
        #[arg(long)]
        disable: bool,
        /// Bypass host suffixes, separated by commas.
        #[arg(long, default_value = "")]
        bypass: String,
        /// Browser impersonation target.
        #[arg(long, default_value = "")]
        impersonate: String,
        /// Selects a cookie jar by id.
        #[arg(long, default_value = "")]
        cookie_jar: String,
        /// Disables cookies.
        #[arg(long)]
        disable_cookies: bool,
        /// Proxy password when the URL does not carry one.
        #[arg(long, default_value = "")]
        password: String,
        /// Deletes the stored proxy password.
        #[arg(long)]
        clear_password: bool,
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
        Command::TasksRecent { limit } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::TasksRecent(
                        watermelon_ipc::proto::TaskRecentRequest { limit },
                    )),
                },
            )
            .await?,
        )?,
        Command::TaskPause { task } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::TasksPause(TaskIdRequest { task_id: task })),
                },
            )
            .await?,
        )?,
        Command::TaskResume { task } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::TasksResume(TaskIdRequest { task_id: task })),
                },
            )
            .await?,
        )?,
        Command::TaskRemove { task } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::TasksRemove(TaskIdRequest { task_id: task })),
                },
            )
            .await?,
        )?,
        Command::Remove { job } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::JobsRemove(JobIdRequest { job_id: job })),
                },
            )
            .await?,
        )?,
        Command::Catalog => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::SystemSnapshot(SystemSnapshotRequest {})),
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
            let mut events = client.subscribe();
            let probe_id = start_probe(&client, probe_run_request::Source::Url(url)).await?;
            wait_probe(&mut events, &probe_id).await?;
        }
        Command::Search { query, limit } => {
            let mut events = client.subscribe();
            let probe_id = start_probe(
                &client,
                probe_run_request::Source::Search(SearchSourceDto { query, limit }),
            )
            .await?;
            wait_probe(&mut events, &probe_id).await?;
        }
        Command::Add {
            url,
            quality,
            audio_format,
            no_ads,
        } => {
            let Some(quality) = Quality::parse(&quality) else {
                return Err(format!("unknown quality `{quality}`"));
            };
            let mut events = client.subscribe();
            let probe_id = start_probe(&client, probe_run_request::Source::Url(url)).await?;
            wait_probe(&mut events, &probe_id).await?;
            let response = call(
                &client,
                Request {
                    kind: Some(request::Kind::JobsCreate(
                        watermelon_ipc::proto::JobCreateRequest {
                            request_id: uuid_like(),
                            probe_id,
                            profile_id: String::new(),
                            title: String::new(),
                            options: Some(download_options(quality, &audio_format, no_ads)),
                            selection: Vec::new(),
                        },
                    )),
                },
            )
            .await?;
            render(response)?;
        }
        Command::Download { url, request_id } => {
            let mut events = client.subscribe();
            let response = call(
                &client,
                Request {
                    kind: Some(request::Kind::QuickDownload(QuickDownloadRequest {
                        request_id: request_id.unwrap_or_else(uuid_like),
                        url,
                    })),
                },
            )
            .await?;
            let job_id = match &response.kind {
                Some(watermelon_ipc::proto::response::Kind::QuickDownload(started)) => {
                    started.job_id.clone()
                }
                _ => String::new(),
            };
            render(response)?;
            if !job_id.is_empty() {
                wait_quick_job(&mut events, &job_id).await?;
            }
        }
        Command::Output => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::OutputRootGet(OutputRootGetRequest {})),
                },
            )
            .await?,
        )?,
        Command::OutputSet { path } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::OutputRootSet(OutputRootSetRequest { path })),
                },
            )
            .await?,
        )?,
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
        Command::SettingsSet {
            theme,
            language,
            autostart,
            quick_cap,
            quick_height,
            quick_no_ads,
            quick_audio,
            quick_audio_format,
        } => {
            let patch = watermelon_ipc::proto::SettingsPatch {
                autostart,
                theme,
                language,
                quick_download_height_cap: quick_cap,
                quick_download_height: quick_height,
                quick_download_remove_ads: quick_no_ads,
                quick_download_audio_only: quick_audio,
                quick_download_audio_format: quick_audio_format,
                ..Default::default()
            };
            render(
                call(
                    &client,
                    Request {
                        kind: Some(request::Kind::SettingsPatch(SettingsPatchRequest {
                            patch: Some(patch),
                            proxy_password: String::new(),
                            clear_proxy_password: false,
                        })),
                    },
                )
                .await?,
            )?
        }
        Command::UpdateCheck => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::UpdateStatus(UpdateStatusRequest {})),
                },
            )
            .await?,
        )?,
        Command::Update => {
            let mut events = client.subscribe();
            let response = call(
                &client,
                Request {
                    kind: Some(request::Kind::UpdatesRun(UpdatesRunRequest {})),
                },
            )
            .await?;
            let terminal = match &response.kind {
                Some(watermelon_ipc::proto::response::Kind::UpdateStatus(status)) => {
                    matches!(status.state.as_str(), "completed" | "failed" | "restarting")
                }
                _ => false,
            };
            render(response)?;
            if !terminal {
                wait_updates(&mut events).await?;
            }
        }
        Command::Diagnostics => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::DiagnosticsExport(
                        DiagnosticsExportRequest {},
                    )),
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
        Command::ToolsInstall => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::ToolsInstall(ToolsInstallRequest {})),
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
        Command::Cookies => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::CookiesList(
                        watermelon_ipc::proto::CookiesListRequest {},
                    )),
                },
            )
            .await?,
        )?,
        Command::CookiesCollect { browser, profile } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::CookiesCollect(CookiesCollectRequest {
                        browser,
                        profile,
                    })),
                },
            )
            .await?,
        )?,
        Command::CookiesImport { path } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::CookiesImport(CookiesImportRequest { path })),
                },
            )
            .await?,
        )?,
        Command::CookiesDelete { jar } => render(
            call(
                &client,
                Request {
                    kind: Some(request::Kind::CookiesDelete(CookieJarIdRequest {
                        jar_id: jar,
                    })),
                },
            )
            .await?,
        )?,
        Command::NetworkSet {
            proxy,
            disable,
            bypass,
            impersonate,
            cookie_jar,
            disable_cookies,
            password,
            clear_password,
        } => {
            let mut proxy_patch: Option<NetworkProxyPatch> = None;
            let mut password_value = password;
            if disable {
                proxy_patch = Some(NetworkProxyPatch {
                    enabled: false,
                    ..NetworkProxyPatch::default()
                });
            } else if !proxy.trim().is_empty() || !bypass.trim().is_empty() {
                // A bypass-only edit keeps the stored address, so the patch is
                // built from the current endpoint and then overridden by the
                // fields the command supplies.
                let response = call(
                    &client,
                    Request {
                        kind: Some(request::Kind::SettingsGet(SettingsGetRequest {})),
                    },
                )
                .await?;
                let stored = match response.kind {
                    Some(response::Kind::Settings(settings)) => settings
                        .network
                        .unwrap_or_default()
                        .proxy
                        .unwrap_or_default(),
                    Some(response::Kind::Error(error)) => {
                        return Err(format!("{}: {}", error.code, error.message));
                    }
                    _ => return Err("unexpected settings response".to_string()),
                };
                let mut patch = NetworkProxyPatch {
                    enabled: true,
                    scheme: if stored.scheme.is_empty() {
                        "http".to_string()
                    } else {
                        stored.scheme
                    },
                    host: stored.host,
                    port: stored.port,
                    username: stored.username,
                    bypass: stored.bypass,
                };
                if !proxy.trim().is_empty() {
                    let Some((endpoint, embedded)) = ProxyEndpoint::from_url(&proxy) else {
                        return Err("invalid proxy url".to_string());
                    };
                    patch.scheme = endpoint.scheme.as_str().to_string();
                    patch.host = endpoint.host;
                    patch.port = endpoint.port as u32;
                    patch.username = endpoint.username.unwrap_or_default();
                    if password_value.is_empty() {
                        password_value = embedded.unwrap_or_default();
                    }
                }
                if !bypass.trim().is_empty() {
                    patch.bypass.clear();
                    for entry in bypass.split([',', ';']) {
                        let trimmed = entry.trim();
                        if !trimmed.is_empty() {
                            patch.bypass.push(trimmed.to_string());
                        }
                    }
                }
                proxy_patch = Some(patch);
            }
            let cookies = if disable_cookies {
                Some(CookieSelectionPatch {
                    enabled: false,
                    jar_id: String::new(),
                })
            } else if !cookie_jar.is_empty() {
                Some(CookieSelectionPatch {
                    enabled: true,
                    jar_id: cookie_jar,
                })
            } else {
                None
            };
            let patch = watermelon_ipc::proto::SettingsPatch {
                proxy: proxy_patch,
                cookies,
                impersonate: if impersonate.is_empty() {
                    None
                } else {
                    Some(impersonate)
                },
                ..Default::default()
            };
            render(
                call(
                    &client,
                    Request {
                        kind: Some(request::Kind::SettingsPatch(SettingsPatchRequest {
                            patch: Some(patch),
                            proxy_password: password_value,
                            clear_proxy_password: clear_password,
                        })),
                    },
                )
                .await?,
            )?
        }
        Command::NetworkTest { proxy, password } => {
            let (dto, embedded) = if proxy.trim().is_empty() {
                (NetworkProxyDto::default(), None)
            } else {
                let Some((endpoint, embedded)) = ProxyEndpoint::from_url(&proxy) else {
                    return Err("invalid proxy url".to_string());
                };
                (
                    NetworkProxyDto {
                        mode: "manual".to_string(),
                        scheme: endpoint.scheme.as_str().to_string(),
                        host: endpoint.host.clone(),
                        port: endpoint.port as u32,
                        username: endpoint.username.clone().unwrap_or_default(),
                        has_password: endpoint.has_password,
                        bypass: Vec::new(),
                    },
                    embedded,
                )
            };
            let password = if password.is_empty() {
                embedded.unwrap_or_default()
            } else {
                password
            };
            render(
                call(
                    &client,
                    Request {
                        kind: Some(request::Kind::NetworkTest(NetworkTestRequest {
                            proxy: Some(dto),
                            password,
                        })),
                    },
                )
                .await?,
            )?
        }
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

async fn start_probe(
    client: &IpcClient,
    source: probe_run_request::Source,
) -> Result<String, String> {
    let response = call(
        client,
        Request {
            kind: Some(request::Kind::ProbeRun(ProbeRunRequest {
                source: Some(source),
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

/// Download options for a headless job.
///
/// They mirror the desktop defaults so a CLI job and a UI job with the same
/// quality behave identically. The audio format only matters for an audio job.
fn download_options(quality: Quality, audio_format: &str, no_ads: bool) -> DownloadOptionsDto {
    DownloadOptionsDto {
        quality: quality.as_str(),
        audio_format: audio_format.to_string(),
        sponsorblock: if no_ads { "remove" } else { "disabled" }.to_string(),
        embed_metadata: true,
        retries: 3,
        concurrent_fragments: 1,
        aria2c_connections: 4,
        aria2c_split: 4,
        aria2c_min_split_size_mb: 1,
        ..DownloadOptionsDto::default()
    }
}

/// Waits until the admitted job leaves source resolution.
///
/// A quick download creates its job before probing, so the first job change is
/// the admission itself. Only the returned job id is observed, which keeps
/// concurrent clients from consuming each other's events.
async fn wait_quick_job(
    events: &mut tokio::sync::broadcast::Receiver<watermelon_ipc::proto::Event>,
    job_id: &str,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("download timed out".to_string());
        }
        match tokio::time::timeout(remaining, events.recv()).await {
            Ok(Ok(event)) => match event.kind {
                Some(event::Kind::JobChanged(change)) => {
                    let Some(job) = change.job else {
                        continue;
                    };
                    if job.id != job_id || job.state == "probing" {
                        continue;
                    }
                    println!("{}  {}  {}", job.id, job.state, job.title);
                    if job.state == "failed" {
                        let detail = job
                            .error
                            .map(|error| {
                                if error.message.is_empty() {
                                    error.code
                                } else {
                                    format!("{}: {}", error.code, error.message)
                                }
                            })
                            .unwrap_or_else(|| "source resolution failed".to_string());
                        return Err(detail);
                    }
                    return Ok(());
                }
                Some(event::Kind::Warning(warning)) => {
                    return Err(format!("{}: {}", warning.code, warning.message));
                }
                _ => {}
            },
            Ok(Err(_)) => return Err("event stream closed".to_string()),
            Err(_) => return Err("download timed out".to_string()),
        }
    }
}

/// Prints update transitions until the pass reaches a terminal state.
async fn wait_updates(
    events: &mut tokio::sync::broadcast::Receiver<watermelon_ipc::proto::Event>,
) -> Result<(), String> {
    loop {
        match events.recv().await {
            Ok(event) => match event.kind {
                Some(event::Kind::UpdateChanged(update)) => {
                    if let Some(status) = update.status {
                        println!("{}", describe_update(&status));
                        if matches!(status.state.as_str(), "completed" | "failed" | "restarting") {
                            return Ok(());
                        }
                    }
                }
                Some(event::Kind::ShuttingDown(shutdown)) if shutdown.for_update => {
                    println!("restarting for update");
                    return Ok(());
                }
                _ => {}
            },
            Err(_) => return Err("event stream closed".to_string()),
        }
    }
}

fn describe_update(status: &watermelon_ipc::proto::UpdateStatusDto) -> String {
    let mut line = format!("state {}", status.state);
    if let Some(application) = &status.application {
        if application.update_available {
            line.push_str(&format!(
                " application {} -> {}",
                application.current_version, application.available_version
            ));
        }
    }
    if let Some(toolchain) = &status.toolchain {
        if toolchain.update_available {
            line.push_str(&format!(
                " toolchain {}",
                toolchain.changed_components.join(",")
            ));
        }
    }
    if !status.error.is_empty() {
        line.push_str(&format!(" error {}", status.error));
    }
    if status.restart_pending {
        line.push_str(" restart pending");
    }
    if !status.restart_error.is_empty() {
        line.push_str(&format!(" restart error {}", status.restart_error));
    }
    line
}

async fn wait_probe(
    events: &mut tokio::sync::broadcast::Receiver<watermelon_ipc::proto::Event>,
    probe_id: &str,
) -> Result<(), String> {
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
                            let heights = if value.video_heights.is_empty() {
                                String::new()
                            } else {
                                let list = value
                                    .video_heights
                                    .iter()
                                    .map(|height| format!("{height}p"))
                                    .collect::<Vec<_>>()
                                    .join(",");
                                format!("  [{list}]")
                            };
                            println!("{}  {}{}", value.index, value.title, heights);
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
            println!("logs      {}", info.logs_dir);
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
                let speed = job
                    .progress
                    .as_ref()
                    .map(|progress| progress.speed_bytes_per_second)
                    .unwrap_or(0);
                let eta = match job.progress.as_ref() {
                    Some(progress) if progress.has_eta => progress.eta_seconds.to_string(),
                    _ => "-".to_string(),
                };
                let quality = job
                    .options
                    .as_ref()
                    .map(|options| options.quality.clone())
                    .unwrap_or_default();
                let audio = job
                    .options
                    .as_ref()
                    .map(|options| options.audio_format.clone())
                    .unwrap_or_default();
                let ads = job
                    .options
                    .as_ref()
                    .map(|options| options.sponsorblock.clone())
                    .unwrap_or_default();
                println!(
                    "{}  {:24}  {}/{}  {}B/s  eta {}  {}/{}  ads {}  {}",
                    job.id,
                    job.state,
                    job.completed_tasks,
                    job.manifest_total,
                    speed,
                    eta,
                    quality,
                    audio,
                    ads,
                    job.title
                );
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Snapshot(snapshot)) => {
            if let Some(catalog) = &snapshot.options_catalog {
                println!("audio formats {}", catalog.audio_formats.join(","));
                println!("default audio {}", catalog.default_audio_format);
                let heights = catalog
                    .video_heights
                    .iter()
                    .map(|height| format!("{height}p"))
                    .collect::<Vec<_>>()
                    .join(",");
                println!("video heights {heights}");
            }
            println!("jobs {}", snapshot.jobs.len());
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Tasks(list)) => {
            for task in list.tasks {
                let preview = if !task.preview_ready {
                    "pending"
                } else if task.thumbnail_path.is_empty() {
                    "missing"
                } else {
                    "ready"
                };
                println!(
                    "{}  {:12}  preview={}  entry={}  {}",
                    task.id, task.state, preview, task.library_entry_id, task.title
                );
                if !task.primary_path.is_empty() {
                    println!("  file {}", task.primary_path);
                }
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
            println!("theme                {}", settings.theme);
            println!("language             {}", settings.language);
            println!("autostart            {}", settings.autostart);
            println!(
                "quick_cap            {}",
                settings.quick_download_height_cap
            );
            println!("quick_height         {}", settings.quick_download_height);
            println!(
                "quick_no_ads         {}",
                settings.quick_download_remove_ads
            );
            println!(
                "quick_audio          {}",
                settings.quick_download_audio_only
            );
            println!(
                "quick_audio_format   {}",
                settings.quick_download_audio_format
            );
            if let Some(network) = &settings.network {
                println!("cookie_mode          {}", network.cookie_mode);
                println!("cookie_jar_id        {}", network.cookie_jar_id);
                println!("impersonate          {}", network.impersonate);
                if let Some(proxy) = &network.proxy {
                    println!("proxy_mode           {}", proxy.mode);
                    println!("proxy_has_password   {}", proxy.has_password);
                    if !proxy.host.is_empty() {
                        println!(
                            "proxy_endpoint       {}://{}:{}",
                            proxy.scheme, proxy.host, proxy.port
                        );
                    }
                }
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Cookies(list)) => {
            for jar in list.jars {
                let marker = if jar.active { "*" } else { " " };
                let usable = if jar.usable { "usable" } else { "unusable" };
                println!(
                    "{} {}  {}  {} cookies  {} domains  {}  {}",
                    marker,
                    jar.id,
                    usable,
                    jar.cookie_count,
                    jar.domains.len(),
                    jar.source,
                    jar.collected_at
                );
            }
            if !list.active_jar_id.is_empty() {
                println!("active {}", list.active_jar_id);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::CookieJar(jar)) => {
            println!("{}  {} cookies", jar.id, jar.cookie_count);
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::NetworkTest(test)) => {
            if test.ok {
                println!(
                    "ok {} ms status {}",
                    test.latency_ms,
                    if test.has_status { test.status } else { 0 }
                );
            } else {
                println!("failed: {}", test.error);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::UpdateStatus(status)) => {
            println!("state     {}", status.state);
            if let Some(application) = &status.application {
                println!("current   {}", application.current_version);
                println!("available {}", application.available_version);
                println!("update    {}", application.update_available);
                if !application.error.is_empty() {
                    println!("app error {}", application.error);
                }
            }
            if let Some(toolchain) = &status.toolchain {
                println!(
                    "tools     {}",
                    if toolchain.installed {
                        "installed"
                    } else {
                        "missing"
                    }
                );
                println!("tools upd {}", toolchain.update_available);
                if !toolchain.changed_components.is_empty() {
                    println!("changed   {}", toolchain.changed_components.join(","));
                }
                if !toolchain.error.is_empty() {
                    println!("tools err {}", toolchain.error);
                }
            }
            if !status.error.is_empty() {
                println!("error     {}", status.error);
            }
            if status.restart_pending {
                println!("restart   pending");
            }
            if !status.restart_error.is_empty() {
                println!("restart err {}", status.restart_error);
            }
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::Diagnostics(payload)) => {
            println!("{}", payload.payload);
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::OutputRoot(root)) => {
            println!("{}  {}", root.id, root.path);
            Ok(())
        }
        Some(watermelon_ipc::proto::response::Kind::QuickDownload(started)) => {
            println!("job {}", started.job_id);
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
