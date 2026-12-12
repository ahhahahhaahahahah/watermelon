//! Job creation.
//!
//! A job is created from a probe result and an explicit selection. The option,
//! naming and toolchain snapshots are frozen at this point.

use chrono::{DateTime, Utc};
use watermelon_domain::{
    DomainError, DownloadOptions, EngineId, Job, JobManifest, JobSource, MediaItem, OutputRootId,
    Profile, ToolchainSetId,
};

pub struct BuildJobParams<'a> {
    pub source: JobSource,
    pub engine_id: EngineId,
    pub toolchain_set_id: Option<ToolchainSetId>,
    pub profile: &'a Profile,
    pub options: DownloadOptions,
    pub output_root_id: Option<OutputRootId>,
    pub title: String,
    pub probe_manifest: &'a JobManifest,
    /// Indices into the probe manifest. Empty means the whole manifest.
    pub selection: &'a [u32],
    pub now: DateTime<Utc>,
}

pub struct JobDraft {
    pub job: Job,
    pub manifest: JobManifest,
}

/// Validates the source and builds a ready job with a bounded manifest.
pub fn build_job(params: BuildJobParams<'_>) -> Result<JobDraft, DomainError> {
    params.source.validate()?;
    params.options.validate()?;
    params.profile.naming.validate()?;

    let mut selected: Vec<MediaItem> = if params.selection.is_empty() {
        params.probe_manifest.items.clone()
    } else {
        let mut items = Vec::with_capacity(params.selection.len());
        for index in params.selection {
            let item = params
                .probe_manifest
                .items
                .iter()
                .find(|item| item.index == *index)
                .ok_or_else(|| DomainError::InvalidOption {
                    field: "selection".to_string(),
                    reason: format!("item {index} is not in the probe manifest"),
                })?;
            items.push(item.clone());
        }
        items
    };

    if selected.is_empty() {
        return Err(DomainError::InvalidSourceUrl {
            reason: "the source produced no downloadable items".to_string(),
        });
    }

    for (position, item) in selected.iter_mut().enumerate() {
        item.index = position as u32;
    }

    let manifest = JobManifest {
        total: selected.len() as u64,
        items: selected,
        truncated: params.probe_manifest.truncated,
    };

    let job = Job::new(
        params.source,
        params.engine_id,
        params.toolchain_set_id,
        Some(params.profile.id),
        params.output_root_id.or(params.options.output_root_id),
        params.title,
        params.options,
        params.profile.naming.clone(),
        manifest.total,
        params.now,
    );

    Ok(JobDraft { job, manifest })
}
