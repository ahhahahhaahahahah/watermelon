//! Core services used at startup and by the API.

use chrono::Utc;
use tokio_util::sync::CancellationToken;
use watermelon_domain::{
    check_version, AppSettings, Capability, CookieMode, JobState, NamingTemplates, OutputRoot,
    OutputRootId, Profile, Quality, QuickDownloadSettings, TaskState, ToolchainRecord,
    VersionCompatibility,
};
use watermelon_ports::{CoreEvent, CoreWarning, LogEntry, LogLevel};
use watermelon_toolchain::{normalize_package, InstallProgress, ProgressSink, ToolchainManifest};

use crate::context::{CoreContext, ToolchainState};
use crate::preview::PreviewState;

/// Format of the installer readiness marker.
///
/// The marker is `2|<set_id>`. The installer only skips its toolchain step when
/// the marker has this format and the referenced set still has a manifest, so a
/// marker left by an older build or a removed set cannot hide a missing
/// toolchain.
const READY_MARKER_VERSION: &str = "2";

/// Creates the default profile and output root when the database is empty.
///
/// The active output folder is the one stored in settings. The record list keeps
/// every folder that ever received artifacts, so a library entry stays
/// addressable after the user selects another folder. Stored references are
/// repaired first: settings outlive the records they point at, and a start must
/// never leave the page showing a cookie jar or a height the core cannot apply.
/// A stored profile that still groups files by uploader is moved to the flat
/// naming preset, so new downloads land directly in the output folder.
pub async fn ensure_defaults(context: &CoreContext) -> Result<(), String> {
    let mut settings = context
        .reload_settings()
        .await
        .map_err(|error| error.to_string())?;
    if repair_settings(context, &mut settings).await? {
        context
            .settings
            .save(&settings)
            .await
            .map_err(|error| error.to_string())?;
        let _ = context.reload_settings().await;
    }

    let mut profiles = context
        .profiles
        .list()
        .await
        .map_err(|error| error.to_string())?;
    if profiles.is_empty() {
        let mut profile = Profile::new("Default".to_string(), Utc::now());
        profile.is_default = true;
        context
            .profiles
            .upsert(&profile)
            .await
            .map_err(|error| error.to_string())?;
        profiles.push(profile);
    }
    repair_naming(context, &profiles).await?;

    let roots = context
        .output_roots
        .list()
        .await
        .map_err(|error| error.to_string())?;
    let root = if roots.is_empty() {
        let path = watermelon_infrastructure::paths::default_output_root();
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        let root = OutputRoot {
            id: OutputRootId::new(),
            path,
            created_at: Utc::now(),
        };
        context
            .output_roots
            .upsert(&root)
            .await
            .map_err(|error| error.to_string())?;
        root
    } else {
        settings
            .output_root
            .and_then(|id| roots.iter().find(|root| root.id == id).cloned())
            .unwrap_or_else(|| roots[0].clone())
    };

    if settings.output_root != Some(root.id) {
        let mut updated = settings;
        updated.output_root = Some(root.id);
        context
            .settings
            .save(&updated)
            .await
            .map_err(|error| error.to_string())?;
        let _ = context.reload_settings().await;
    }

    Ok(())
}

/// Replaces stored references that no longer resolve.
///
/// A cookie jar can be deleted by another client, and a height can be stored by
/// a build that accepted another range. A stale reference must not survive a
/// start: a quick download would then either run without the cookies the switch
/// promises or fail validation before it reaches the queue. The network service
/// also removes rows whose encrypted contents are gone and folds duplicate
/// browser jars, because a list of identical sources is not a choice.
async fn repair_settings(
    context: &CoreContext,
    settings: &mut AppSettings,
) -> Result<bool, String> {
    let mut repaired = false;
    let repair = context.network.prune().await?;
    if repair.changed {
        repaired = true;
    }
    if settings.network.cookies.mode == CookieMode::Jar
        && settings.network.cookies.jar_id != repair.selected
    {
        settings.network.cookies.jar_id = repair.selected;
        repaired = true;
    }
    if !(1..=Quality::MAX_HEIGHT).contains(&settings.quick_download.height) {
        let default_height = QuickDownloadSettings::default().height;
        context.logger.log(
            LogEntry::new(
                LogLevel::Warn,
                "settings",
                "quick download height is invalid",
            )
            .field("height", settings.quick_download.height.to_string())
            .field("replacement", default_height.to_string()),
        );
        settings.quick_download.height = default_height;
        repaired = true;
    }
    Ok(repaired)
}

/// Naming templates that grouped every download by uploader or artist.
///
/// The application writes every download directly into the output folder, so a
/// stored profile that still carries this exact set is moved to the flat preset
/// at start. A profile with any edited template is a user choice and stays as
/// it is.
const GROUPED_NAMING: [&str; 3] = [
    "{uploader|default:Unknown}/{title} [{id}]",
    "{artist|default:Unknown Artist}/{title} [{id}]",
    "{uploader|default:Unknown}/{title}/{index:03} - {id}",
];

/// Starts preview attempts for stored tasks and removes orphaned preview files.
///
/// A preview is interface state, so it can always be produced again from the
/// saved manifest. Running this at start makes the downloads section complete
/// before the window appears, and dropping directories of removed tasks keeps
/// the data directory from growing forever.
pub async fn ensure_previews(context: &CoreContext) -> Result<(), String> {
    let tasks = context
        .tasks
        .recent_tasks(10_000)
        .await
        .map_err(|error| error.to_string())?;
    let mut known = std::collections::HashSet::new();
    let mut groups: std::collections::HashMap<
        watermelon_domain::JobId,
        Vec<&watermelon_domain::Task>,
    > = std::collections::HashMap::new();
    for task in &tasks {
        known.insert(task.id);
        if context.previews.cache().state(task.id) == PreviewState::Pending {
            groups.entry(task.job_id).or_default().push(task);
        }
    }
    for (job_id, group) in groups {
        let Ok(Some(manifest)) = context.store.load_manifest(job_id).await else {
            continue;
        };
        for task in group {
            let thumbnail = manifest
                .items
                .iter()
                .find(|item| item.index == task.index)
                .and_then(|item| item.thumbnail_url.clone());
            context.previews.ensure(task.clone(), thumbnail);
        }
    }
    context.previews.cache().retain(&known);
    Ok(())
}

/// Moves a stored profile that still carries the grouped preset to the flat one.
async fn repair_naming(context: &CoreContext, profiles: &[Profile]) -> Result<(), String> {
    let flat = NamingTemplates::default();
    for profile in profiles {
        if profile.naming.video != GROUPED_NAMING[0]
            || profile.naming.audio != GROUPED_NAMING[1]
            || profile.naming.gallery != GROUPED_NAMING[2]
        {
            continue;
        }
        let mut updated = profile.clone();
        updated.naming = flat.clone();
        context
            .profiles
            .upsert(&updated)
            .await
            .map_err(|error| error.to_string())?;
        context.logger.log(
            LogEntry::new(LogLevel::Info, "settings", "naming preset is flat")
                .field("profile_id", updated.id.to_string()),
        );
    }
    Ok(())
}

/// Checks whether the engine version in a toolchain set is inside the range the
/// adapter was built for.
///
/// The toolchain resolves the newest upstream releases, so the installed engine
/// can be newer than the build the adapter was validated against. A version
/// below the minimum lacks features the adapter calls and is rejected; a newer
/// version is accepted with a warning, because blocking it would deny upstream
/// fixes and tie the toolchain to application releases.
pub fn toolchain_compatibility(
    context: &CoreContext,
    manifest: &ToolchainManifest,
) -> VersionCompatibility {
    let Some(descriptor) = context
        .engines
        .descriptors()
        .iter()
        .find(|descriptor| {
            descriptor
                .required_capabilities
                .contains(&Capability::YtDlp)
        })
        .cloned()
    else {
        return VersionCompatibility::Compatible;
    };
    let installed = manifest
        .python_package("yt-dlp")
        .map(|package| package.version.clone())
        .unwrap_or_default();
    check_version(
        &installed,
        &descriptor.min_tool_version,
        &descriptor.tested_tool_version,
    )
}

/// Logs a set that is newer than the validated version.
///
/// The user does not choose tool versions, so this is a diagnostic record, not
/// a warning that asks for an action.
fn warn_untested(context: &CoreContext, compatibility: &VersionCompatibility) {
    if !compatibility.is_untested() {
        return;
    }
    context.logger.log(
        LogEntry::new(
            LogLevel::Warn,
            "toolchain",
            "toolchain is outside the validated range",
        )
        .field("code", compatibility.code())
        .field("detail", compatibility.message()),
    );
}

/// Rejects a set below the minimum and warns about a newer one.
fn check_gate(context: &CoreContext, compatibility: &VersionCompatibility) -> Result<(), String> {
    if !compatibility.is_supported() {
        return Err(format!(
            "{}: {}",
            compatibility.code(),
            compatibility.message()
        ));
    }
    warn_untested(context, compatibility);
    Ok(())
}

/// Loads the active toolchain record and resolves its paths.
pub async fn load_active_toolchain(
    context: &CoreContext,
) -> Result<Option<ToolchainState>, String> {
    let record = match context.toolchain_store.active().await {
        Ok(record) => record,
        Err(error) => {
            // A record written by an older build cannot be activated. It is
            // treated as absent so the next install replaces it.
            context.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "toolchain",
                    "active toolchain record is unreadable",
                )
                .field("error", error.to_string()),
            );
            clear_ready_marker(context);
            return Ok(None);
        }
    };
    let Some(record) = record else {
        clear_ready_marker(context);
        return Ok(None);
    };

    let manifest: ToolchainManifest = match serde_json::from_str(&record.manifest_json) {
        Ok(manifest) => manifest,
        Err(error) => {
            // A record written by an older build may not match the current
            // manifest shape. It cannot be activated, so the core starts
            // without a toolchain and the next install replaces it.
            context.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "toolchain",
                    "active toolchain record is unreadable",
                )
                .field("set_id", record.set_id.clone())
                .field("error", error.to_string()),
            );
            clear_ready_marker(context);
            return Ok(None);
        }
    };
    let compatibility = toolchain_compatibility(context, &manifest);
    if !compatibility.is_supported() {
        context.logger.log(
            LogEntry::new(
                LogLevel::Error,
                "toolchain",
                "active toolchain is not supported by this application",
            )
            .field("code", compatibility.code())
            .field("detail", compatibility.message()),
        );
        clear_ready_marker(context);
        return Ok(None);
    }
    warn_untested(context, &compatibility);

    let resolver = context.toolchain.resolver();
    let Some((paths, capabilities)) = resolver.resolve(&record.set_id, &manifest) else {
        context.logger.log(LogEntry::new(
            LogLevel::Warn,
            "toolchain",
            "active toolchain is incomplete on disk",
        ));
        clear_ready_marker(context);
        return Ok(None);
    };
    let missing = capabilities.missing(&context.engines.required_capabilities());
    if !missing.is_empty() {
        // A set that cannot satisfy the default engine would fail every
        // download. It is reported as absent so the next install replaces it.
        context.logger.log(
            LogEntry::new(
                LogLevel::Error,
                "toolchain",
                "active toolchain lacks required capabilities",
            )
            .field(
                "missing",
                missing
                    .iter()
                    .map(|capability| capability.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        );
        clear_ready_marker(context);
        return Ok(None);
    }

    let state = ToolchainState {
        set_id: record.set_id.clone(),
        paths,
        capabilities,
    };
    *context.toolchain_state.write().await = Some(ToolchainState {
        set_id: state.set_id.clone(),
        paths: state.paths.clone(),
        capabilities: state.capabilities.clone(),
    });
    write_ready_marker(context, &state.set_id);

    Ok(Some(state))
}

/// Result of comparing the active toolchain with the upstream channels.
#[derive(Debug, Clone, Default)]
pub struct ToolchainCheck {
    pub installed: bool,
    pub update_available: bool,
    pub changed_components: Vec<String>,
    pub set_id: String,
    pub error: String,
}

/// Compares the active set with the live channels without downloading anything.
pub async fn check_toolchain(context: &CoreContext) -> ToolchainCheck {
    let record = match context.toolchain_store.active().await {
        Ok(record) => record,
        Err(error) => {
            context.logger.log(
                LogEntry::new(LogLevel::Warn, "toolchain", "toolchain check failed")
                    .field("error", error.to_string()),
            );
            return ToolchainCheck {
                error: "toolchain.store".to_string(),
                ..ToolchainCheck::default()
            };
        }
    };
    let Some(record) = record else {
        return ToolchainCheck {
            update_available: true,
            ..ToolchainCheck::default()
        };
    };
    let manifest: ToolchainManifest = match serde_json::from_str(&record.manifest_json) {
        Ok(manifest) => manifest,
        Err(error) => {
            context.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "toolchain",
                    "toolchain manifest is unreadable",
                )
                .field("set_id", record.set_id.clone())
                .field("error", error.to_string()),
            );
            return ToolchainCheck {
                installed: true,
                set_id: record.set_id,
                error: "toolchain.manifest_invalid".to_string(),
                ..ToolchainCheck::default()
            };
        }
    };
    match context.toolchain.latest_versions().await {
        Ok(latest) => {
            let changed = latest.changes(&manifest);
            ToolchainCheck {
                installed: true,
                update_available: !changed.is_empty(),
                changed_components: changed,
                set_id: record.set_id,
                error: String::new(),
            }
        }
        Err(error) => {
            context.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "toolchain",
                    "toolchain channels are unavailable",
                )
                .field("error", error),
            );
            ToolchainCheck {
                installed: true,
                set_id: record.set_id,
                error: "toolchain.check_failed".to_string(),
                ..ToolchainCheck::default()
            }
        }
    }
}

/// Result of one install pass.
pub struct ToolchainInstallOutcome {
    pub record: ToolchainRecord,
    /// True when a new set was downloaded and activated.
    pub installed: bool,
    /// Components whose version differs from the previously active set.
    pub changed_components: Vec<String>,
}

/// Resolves the newest toolchain, installs it and activates it.
///
/// A set that already matches every upstream version is activated without
/// downloading it again. The install mutex keeps two requests from resolving
/// into the same scratch directory.
pub async fn install_toolchain(
    context: &CoreContext,
    progress: ProgressSink,
    cancel: CancellationToken,
) -> Result<ToolchainInstallOutcome, String> {
    let _guard = context
        .toolchain_install
        .try_lock()
        .map_err(|_| "toolchain.install_in_progress".to_string())?;

    let active = context.toolchain_store.active().await.ok().flatten();
    let active_manifest = active
        .as_ref()
        .and_then(|record| serde_json::from_str::<ToolchainManifest>(&record.manifest_json).ok());

    if let Some(record) = &active {
        if let Some(manifest) = &active_manifest {
            match context.toolchain.latest_versions().await {
                Ok(latest) if latest.changes(manifest).is_empty() => {
                    progress(InstallProgress::HealthChecking);
                    let activated = activate_record(context, record.clone()).await?;
                    progress(InstallProgress::Completed {
                        set_id: activated.set_id.clone(),
                    });
                    return Ok(ToolchainInstallOutcome {
                        record: activated,
                        installed: false,
                        changed_components: Vec::new(),
                    });
                }
                Ok(_) => {}
                Err(error) => {
                    // The active set is usable even when the channel cannot be
                    // reached. A metadata failure must not block an installer
                    // run on a machine that already has working tools.
                    context.logger.log(
                        LogEntry::new(
                            LogLevel::Warn,
                            "toolchain",
                            "toolchain update check failed; using the active set",
                        )
                        .field("error", error),
                    );
                    progress(InstallProgress::HealthChecking);
                    let activated = activate_record(context, record.clone()).await?;
                    progress(InstallProgress::Completed {
                        set_id: activated.set_id.clone(),
                    });
                    return Ok(ToolchainInstallOutcome {
                        record: activated,
                        installed: false,
                        changed_components: Vec::new(),
                    });
                }
            }
        }
    }

    let resolved = match context
        .toolchain
        .resolve_latest(cancel.clone(), progress.clone())
        .await
    {
        Ok(resolved) => resolved,
        Err(error) => {
            let _ = std::fs::remove_dir_all(context.toolchain.layout().work_dir());
            return Err(error);
        }
    };
    let set_id = resolved.manifest.set_id.clone();

    if let Some(record) = context
        .toolchain_store
        .list()
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|record| record.set_id == set_id)
    {
        let _ = std::fs::remove_dir_all(context.toolchain.layout().work_dir());
        let changed = serde_json::from_str::<ToolchainManifest>(&record.manifest_json)
            .map(|manifest| changed_components(active_manifest.as_ref(), &manifest))
            .unwrap_or_default();
        progress(InstallProgress::HealthChecking);
        let activated = activate_record(context, record).await?;
        progress(InstallProgress::Completed {
            set_id: activated.set_id.clone(),
        });
        return Ok(ToolchainInstallOutcome {
            record: activated,
            installed: false,
            changed_components: changed,
        });
    }

    let compatibility = toolchain_compatibility(context, &resolved.manifest);
    if let Err(error) = check_gate(context, &compatibility) {
        let _ = std::fs::remove_dir_all(context.toolchain.layout().work_dir());
        return Err(error);
    }

    let changed = changed_components(active_manifest.as_ref(), &resolved.manifest);
    let installed = context
        .toolchain
        .install_resolved(resolved, cancel, progress.clone())
        .await?;

    context
        .toolchain_store
        .insert(&installed.record)
        .await
        .map_err(|error| error.to_string())?;
    context
        .toolchain_store
        .activate(&installed.record.set_id)
        .await
        .map_err(|error| error.to_string())?;

    *context.toolchain_state.write().await = Some(ToolchainState {
        set_id: installed.record.set_id.clone(),
        paths: installed.paths.clone(),
        capabilities: installed.capabilities.clone(),
    });
    write_ready_marker(context, &installed.record.set_id);

    context
        .events
        .publish(CoreEvent::ToolchainChanged(installed.record.clone()));

    if let Err(error) = cleanup_toolchains(context).await {
        context.logger.log(
            LogEntry::new(LogLevel::Warn, "toolchain", "toolchain cleanup failed")
                .field("error", error),
        );
    }

    progress(InstallProgress::Completed {
        set_id: installed.record.set_id.clone(),
    });

    Ok(ToolchainInstallOutcome {
        record: installed.record,
        installed: true,
        changed_components: changed,
    })
}

/// Activates an already installed set after verifying its health.
pub async fn activate_toolchain(
    context: &CoreContext,
    set_id: &str,
) -> Result<ToolchainRecord, String> {
    let _guard = context
        .toolchain_install
        .try_lock()
        .map_err(|_| "toolchain.install_in_progress".to_string())?;
    let records = context
        .toolchain_store
        .list()
        .await
        .map_err(|error| error.to_string())?;
    let record = records
        .into_iter()
        .find(|record| record.set_id == set_id)
        .ok_or_else(|| "toolchain.not_found".to_string())?;
    activate_record(context, record).await
}

/// Health-checks a stored record, activates it and publishes the change.
async fn activate_record(
    context: &CoreContext,
    record: ToolchainRecord,
) -> Result<ToolchainRecord, String> {
    let set_id = record.set_id.clone();
    let manifest: ToolchainManifest =
        serde_json::from_str(&record.manifest_json).map_err(|error| error.to_string())?;
    let compatibility = toolchain_compatibility(context, &manifest);
    check_gate(context, &compatibility)?;

    let report = context
        .toolchain
        .check_installed(&manifest, &set_id)
        .await?;
    if !report.healthy {
        context
            .toolchain_store
            .update_health(&set_id, &report.summary())
            .await
            .map_err(|error| error.to_string())?;
        return Err(format!(
            "toolchain health check failed: {}",
            report.summary()
        ));
    }

    let resolver = context.toolchain.resolver();
    let Some((paths, capabilities)) = resolver.resolve(&set_id, &manifest) else {
        return Err("toolchain is incomplete on disk".to_string());
    };

    context
        .toolchain_store
        .activate(&set_id)
        .await
        .map_err(|error| error.to_string())?;
    context
        .toolchain_store
        .update_health(&set_id, &report.summary())
        .await
        .map_err(|error| error.to_string())?;

    *context.toolchain_state.write().await = Some(ToolchainState {
        set_id: set_id.clone(),
        paths,
        capabilities,
    });
    write_ready_marker(context, &set_id);

    let mut activated = record;
    activated.active = true;
    activated.health = report.summary();
    context
        .events
        .publish(CoreEvent::ToolchainChanged(activated.clone()));
    Ok(activated)
}

/// Resolves an installed toolchain set for a job created with it.
///
/// A job stores the set it was created with. Resolving that set instead of the
/// active one keeps the tools stable when a newer set is installed.
pub async fn toolchain_state_for(
    context: &CoreContext,
    set_id: &str,
) -> Result<ToolchainState, String> {
    let records = context
        .toolchain_store
        .list()
        .await
        .map_err(|error| error.to_string())?;
    let record = records
        .into_iter()
        .find(|record| record.set_id == set_id)
        .ok_or_else(|| "toolchain.not_installed".to_string())?;
    let manifest: ToolchainManifest =
        serde_json::from_str(&record.manifest_json).map_err(|error| error.to_string())?;
    let compatibility = toolchain_compatibility(context, &manifest);
    if !compatibility.is_supported() {
        return Err(format!(
            "{}: {}",
            compatibility.code(),
            compatibility.message()
        ));
    }
    let (paths, capabilities) = context
        .toolchain
        .resolver()
        .resolve(set_id, &manifest)
        .ok_or_else(|| "toolchain.incomplete".to_string())?;
    let missing = capabilities.missing(&context.engines.required_capabilities());
    if !missing.is_empty() {
        return Err(format!(
            "toolchain.incomplete: missing {}",
            missing
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    Ok(ToolchainState {
        set_id: set_id.to_string(),
        capabilities,
        paths,
    })
}

/// Converts an installation step into a core event.
pub fn install_progress_event(progress: InstallProgress) -> CoreEvent {
    let (stage, component, downloaded, total, has_total, set_id) = match progress {
        InstallProgress::Resolving => ("resolving", String::new(), 0, 0, false, String::new()),
        InstallProgress::DownloadingComponent {
            component,
            downloaded,
            total,
        } => (
            "downloading",
            component,
            downloaded,
            total,
            total > 0,
            String::new(),
        ),
        InstallProgress::Extracting { component } => {
            ("extracting", component, 0, 0, false, String::new())
        }
        InstallProgress::CreatingVenv => ("venv", String::new(), 0, 0, false, String::new()),
        InstallProgress::InstallingPackages => {
            ("packages", String::new(), 0, 0, false, String::new())
        }
        InstallProgress::HealthChecking => ("health", String::new(), 0, 0, false, String::new()),
        InstallProgress::Completed { set_id } => ("completed", String::new(), 0, 0, false, set_id),
    };
    CoreEvent::ToolchainInstallProgress {
        stage: stage.to_string(),
        component,
        downloaded,
        total,
        has_total,
        set_id,
        error: None,
    }
}

/// Writes the marker the installer uses to skip a second download.
fn write_ready_marker(context: &CoreContext, set_id: &str) {
    let root = context.data_dir.join("toolchain");
    if std::fs::create_dir_all(&root).is_err() {
        return;
    }
    let content = format!("{READY_MARKER_VERSION}|{set_id}");
    let _ = std::fs::write(root.join(".ready"), content);
}

/// Removes a marker that no longer describes a usable set.
fn clear_ready_marker(context: &CoreContext) {
    let _ = std::fs::remove_file(context.data_dir.join("toolchain").join(".ready"));
}

/// Removes sets that no job references, keeping the configured number.
pub async fn cleanup_toolchains(context: &CoreContext) -> Result<(), String> {
    let settings = context.settings_snapshot().await;
    let keep = settings.keep_toolchain_sets.max(1) as usize;
    let referenced = context
        .toolchain_store
        .referenced_set_ids()
        .await
        .map_err(|error| error.to_string())?;
    let active = context.toolchain_store.active().await.unwrap_or(None);

    let records = context
        .toolchain_store
        .list()
        .await
        .map_err(|error| error.to_string())?;

    let mut candidates: Vec<ToolchainRecord> = records
        .into_iter()
        .filter(|record| !referenced.contains(&record.set_id))
        .filter(|record| {
            active
                .as_ref()
                .map(|active| active.set_id != record.set_id)
                .unwrap_or(true)
        })
        .collect();

    let retained = candidates.len().saturating_sub(keep);
    if retained == 0 {
        return Ok(());
    }
    candidates.sort_by_key(|record| record.installed_at);

    for record in candidates.into_iter().take(retained) {
        if let Err(error) = context.toolchain.remove(&record.set_id) {
            context.logger.log(
                LogEntry::new(LogLevel::Warn, "toolchain", "set removal failed")
                    .field("set_id", record.set_id.clone())
                    .field("error", error),
            );
            continue;
        }
        let _ = context.toolchain_store.remove(&record.set_id).await;
    }

    Ok(())
}

/// Resets jobs and tasks that were running when the core stopped.
pub async fn recover_interrupted(context: &CoreContext) -> Result<u64, String> {
    let count = context
        .tasks
        .reset_interrupted()
        .await
        .map_err(|error| error.to_string())?;
    if count > 0 {
        context.events.publish(CoreEvent::Warning(CoreWarning {
            code: "core.interrupted".to_string(),
            message: format!("{count} tasks were interrupted and can be resumed"),
        }));
    }
    Ok(count)
}

/// Rebuilds job progress counters from tasks stored before a restart.
///
/// Job progress lives in memory because engine ticks are too frequent for the
/// database. After a restart the cache is empty, so every job total and every
/// completed or failed task is seeded from the database once. Job cards and the
/// CLI then report the same counters they reported before the restart.
pub async fn seed_progress(context: &CoreContext) -> Result<(), String> {
    let jobs = context
        .store
        .list_jobs(1000)
        .await
        .map_err(|error| error.to_string())?;
    for job in jobs {
        context.progress.set_job_total(job.id, job.manifest_total);
    }
    let finished = context
        .tasks
        .finished_task_states()
        .await
        .map_err(|error| error.to_string())?;
    for (task_id, job_id, failed) in finished {
        context.progress.seed_finished(task_id, job_id, failed);
    }
    Ok(())
}

/// Returns the active default profile, creating one when the database is empty.
pub async fn default_profile(context: &CoreContext) -> Result<Profile, String> {
    let profiles = context
        .profiles
        .list()
        .await
        .map_err(|error| error.to_string())?;
    if let Some(profile) = profiles.iter().find(|profile| profile.is_default) {
        return Ok(profile.clone());
    }
    if let Some(profile) = profiles.first() {
        return Ok(profile.clone());
    }
    let mut profile = Profile::new("Default".to_string(), Utc::now());
    profile.is_default = true;
    context
        .profiles
        .upsert(&profile)
        .await
        .map_err(|error| error.to_string())?;
    Ok(profile)
}

/// Counts tasks that still need work. Used by diagnostics.
pub async fn pending_count(context: &CoreContext) -> u64 {
    context
        .tasks
        .recent_tasks(1000)
        .await
        .map(|tasks| {
            tasks
                .iter()
                .filter(|task| {
                    matches!(
                        task.state,
                        TaskState::Pending | TaskState::Running | TaskState::Finalizing
                    )
                })
                .count() as u64
        })
        .unwrap_or(0)
}

/// Counts active jobs. Used by diagnostics.
pub async fn active_jobs(context: &CoreContext) -> u64 {
    context
        .store
        .list_jobs(1000)
        .await
        .map(|jobs| {
            jobs.iter()
                .filter(|job| {
                    matches!(
                        job.state,
                        JobState::Queued | JobState::Running | JobState::Paused
                    )
                })
                .count() as u64
        })
        .unwrap_or(0)
}

/// Component ids whose version differs between two manifests.
fn changed_components(
    previous: Option<&ToolchainManifest>,
    next: &ToolchainManifest,
) -> Vec<String> {
    let mut changed = Vec::new();
    for component in &next.components {
        let same = previous
            .and_then(|manifest| {
                manifest
                    .components
                    .iter()
                    .find(|value| value.id == component.id)
            })
            .map(|value| value.version == component.version)
            .unwrap_or(false);
        if !same {
            changed.push(component.id.clone());
        }
    }
    for package in &next.python_packages {
        let same = previous
            .and_then(|manifest| {
                manifest
                    .python_packages
                    .iter()
                    .find(|value| normalize_package(&value.id) == normalize_package(&package.id))
            })
            .map(|value| value.version == package.version)
            .unwrap_or(false);
        if !same {
            changed.push(package.id.clone());
        }
    }
    changed.sort();
    changed.dedup();
    changed
}
