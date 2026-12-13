//! Periodic maintenance.
//!
//! The daemon checks the application release channel and the toolchain channels
//! when it starts and then once per interval while it runs. A found application
//! update is installed silently; a found toolchain update is installed and
//! activated in place. Both checks are unconditional: the user does not choose
//! whether the application stays current.

use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::update_coordinator::UpdateCoordinator;

const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Starts the maintenance loop.
///
/// The first tick runs immediately, so a client that starts the core does not
/// wait for the first interval to learn about a new release.
pub fn spawn(cancel: CancellationToken, updates: Arc<UpdateCoordinator>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(CHECK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = ticker.tick() => {
                    updates.execute().await;
                }
            }
        }
    });
}
