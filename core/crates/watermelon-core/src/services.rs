//! Core services used at startup and by the API.

use std::sync::Arc;

use chrono::Utc;
use watermelon_domain::{JobState, OutputRoot, OutputRootId, Profile, TaskState, ToolchainRecord};
use watermelon_ports::{CoreEvent, CoreWarning, EventBus, LogEntry, LogLevel};
use watermelon_toolchain::{InstallProgress, ToolchainManifest};

use crate::context::{CoreContext, ToolchainState};

/// Creates the default profile and output root when the database is empty.
pub async fn ensure_defaults(context: &CoreContext) -> Result<(), String> {
    let settings = context
        .reload_settings()
        .await
        .map_err(|error| error.to_string())?;

    let profiles = context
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
    }

    let roots = context
        .output_roots
        .list()
        .await
        .map_err(|error| error.to_string())?;
    if roots.is_empty() {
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

        let mut updated = settings.clone();
        updated.default_output_root = Some(root.id);
        context
            .settings
            .save(&updated)
            .await
            .map_err(|error| error.to_string())?;
        let _ = context.reload_settings().await;
    }

    Ok(())
}

/// Loads the active toolchain record and resolves its paths.
pub async fn load_active_toolchain(
    context: &CoreContext,
) -> Result<Option<ToolchainState>, String> {
    let Some(record) = context
        .toolchain_store
        .active()
        .await
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };

    let manifest: ToolchainManifest =
        serde_json::from_str(&record.manifest_json).map_err(|error| error.to_string())?;
    let resolver = context.toolchain.resolver();
    let Some((paths, capabilities)) = resolver.resolve(&record.set_id, &manifest) else {
        context.logger.log(LogEntry::new(
            LogLevel::Warn,
            "toolchain",
            "active toolchain is incomplete on disk",
        ));
        return Ok(None);
    };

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

    Ok(Some(state))
}

/// Installs a toolchain set and activates it on success.
pub async fn install_toolchain(
    context: &CoreContext,
    manifest_url: &str,
    bus: Arc<dyn EventBus>,
) -> Result<ToolchainRecord, String> {
    let progress_bus = bus.clone();
    let sink: Arc<dyn Fn(InstallProgress) + Send + Sync> = Arc::new(move |progress| {
        let event = match progress {
            InstallProgress::DownloadingManifest => CoreEvent::ToolchainInstallProgress {
                stage: "manifest".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::VerifyingManifest => CoreEvent::ToolchainInstallProgress {
                stage: "verifying_manifest".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::DownloadingComponent {
                component,
                downloaded,
                total,
            } => CoreEvent::ToolchainInstallProgress {
                stage: "downloading".to_string(),
                component,
                downloaded,
                total,
                has_total: total > 0,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::Extracting { component } => CoreEvent::ToolchainInstallProgress {
                stage: "extracting".to_string(),
                component,
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::CreatingVenv => CoreEvent::ToolchainInstallProgress {
                stage: "venv".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::InstallingPackages => CoreEvent::ToolchainInstallProgress {
                stage: "packages".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::HealthChecking => CoreEvent::ToolchainInstallProgress {
                stage: "health".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id: String::new(),
                error: None,
            },
            InstallProgress::Completed { set_id } => CoreEvent::ToolchainInstallProgress {
                stage: "completed".to_string(),
                component: String::new(),
                downloaded: 0,
                total: 0,
                has_total: false,
                set_id,
                error: None,
            },
        };
        progress_bus.publish(event);
    });

    let installed = context
        .toolchain
        .install(
            manifest_url,
            tokio_util::sync::CancellationToken::new(),
            sink,
        )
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

    bus.publish(CoreEvent::ToolchainChanged(installed.record.clone()));

    cleanup_toolchains(context).await?;

    Ok(installed.record)
}

/// Activates an already installed set after verifying its health.
pub async fn activate_toolchain(
    context: &CoreContext,
    set_id: &str,
    bus: Arc<dyn EventBus>,
) -> Result<ToolchainRecord, String> {
    let records = context
        .toolchain_store
        .list()
        .await
        .map_err(|error| error.to_string())?;
    let record = records
        .into_iter()
        .find(|record| record.set_id == set_id)
        .ok_or_else(|| "toolchain.not_found".to_string())?;

    let manifest: ToolchainManifest =
        serde_json::from_str(&record.manifest_json).map_err(|error| error.to_string())?;
    let report = context.toolchain.check_installed(&manifest, set_id).await?;
    if !report.healthy {
        context
            .toolchain_store
            .update_health(set_id, &report.summary())
            .await
            .map_err(|error| error.to_string())?;
        return Err(format!(
            "toolchain health check failed: {}",
            report.summary()
        ));
    }

    let resolver = context.toolchain.resolver();
    let Some((paths, capabilities)) = resolver.resolve(set_id, &manifest) else {
        return Err("toolchain is incomplete on disk".to_string());
    };

    context
        .toolchain_store
        .activate(set_id)
        .await
        .map_err(|error| error.to_string())?;
    context
        .toolchain_store
        .update_health(set_id, &report.summary())
        .await
        .map_err(|error| error.to_string())?;

    *context.toolchain_state.write().await = Some(ToolchainState {
        set_id: set_id.to_string(),
        paths,
        capabilities,
    });

    let mut activated = record.clone();
    activated.active = true;
    activated.health = report.summary();
    bus.publish(CoreEvent::ToolchainChanged(activated.clone()));
    Ok(activated)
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
    let active = context
        .toolchain_store
        .active()
        .await
        .map_err(|error| error.to_string())?;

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
