//! Periodic maintenance.
//!
//! The daemon checks the application release channel and the toolchain channels
//! when it starts and then once per interval while it runs. An application
//! update is installed silently; a toolchain update is installed and activated
//! in place. Both checks are unconditional: the user does not choose whether the
//! application stays current.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use watermelon_ports::{LogEntry, LogLevel};
use watermelon_toolchain::{ProgressSink, ToolchainManifest};

use crate::context::CoreContext;
use crate::scheduler::SchedulerCommand;
use crate::services;

const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Starts the maintenance loop.
///
/// The first tick runs immediately, so a client that starts the core does not
/// wait for the first interval to learn about a new release.
pub fn spawn(
    context: Arc<CoreContext>,
    scheduler: mpsc::Sender<SchedulerCommand>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(CHECK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = ticker.tick() => {
                    match services::apply_application_update(&context, &scheduler, &cancel).await {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(error) => {
                            log_failure(&context, "application update check failed", error);
                        }
                    }
                    if let Err(error) = refresh_toolchain(&context).await {
                        log_failure(&context, "toolchain refresh failed", error);
                    }
                }
            }
        }
    });
}

/// Installs the newest toolchain when the active set is missing or outdated.
async fn refresh_toolchain(context: &CoreContext) -> Result<(), String> {
    let active = context.toolchain_store.active().await.unwrap_or(None);
    let outdated = match active {
        None => true,
        Some(record) => match serde_json::from_str::<ToolchainManifest>(&record.manifest_json) {
            Ok(manifest) => {
                let latest = context.toolchain.latest_versions().await?;
                !latest.differs(&manifest).is_empty()
            }
            Err(_) => true,
        },
    };
    if !outdated {
        return Ok(());
    }
    let events = context.events.clone();
    let sink: ProgressSink =
        Arc::new(move |step| events.publish(services::install_progress_event(step)));
    services::install_toolchain(context, sink).await?;
    Ok(())
}

fn log_failure(context: &CoreContext, message: &str, error: String) {
    context
        .logger
        .log(LogEntry::new(LogLevel::Warn, "maintenance", message).field("error", error));
}
