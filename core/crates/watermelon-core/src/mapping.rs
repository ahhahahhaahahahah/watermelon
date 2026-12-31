//! Domain to protocol mapping.
//!
//! The UI never sees domain types. Every field is converted explicitly, so a
//! domain change cannot silently alter the wire format.

use std::collections::HashMap;

use watermelon_domain::{
    AppSettings, Artifact, AudioFormat, CookieJar, CookieMode, CookieSettings, DownloadOptions,
    Job, JobProgress, Language, LibraryEntry, LibraryEntryId, MediaItem, NamingTemplates,
    NetworkSettings, OutputRootId, Profile, ProxyEndpoint, ProxyMode, ProxyScheme, ProxySettings,
    Quality, Task, TaskProgress, ThemeMode, ToolchainRecord, UpdateStatus,
};
use watermelon_ipc::proto::{
    probe_event_dto, ArtifactDto, CookieJarDto, CookieSelectionPatch, DownloadOptionsCatalogDto,
    DownloadOptionsDto, ErrorDto, JobDto, JobProgressDto, LibraryEntryDto, LogsDto,
    NamingTemplatesDto, NetworkProxyDto, NetworkProxyPatch, NetworkSettingsDto, NetworkTestDto,
    ProbeEventDto, ProbeFinishedEventDto, ProbeItemDto, ProbeItemEventDto, ProbeProgressEventDto,
    ProfileDto, SettingsDto, SettingsPatch, TaskDto, TaskProgressDto, ToolchainComponentDto,
    ToolchainDto, UpdateApplicationDto, UpdateStatusDto, UpdateToolchainDto,
};
use watermelon_ports::{ProbeEvent, ProxyTest};

use crate::preview::PreviewState;

fn error_to_dto(error: &watermelon_domain::ErrorInfo) -> ErrorDto {
    ErrorDto {
        code: error.code.clone(),
        message: error.message.clone(),
        trace_id: String::new(),
        parameters: Vec::new(),
    }
}

pub fn options_to_dto(options: &DownloadOptions) -> DownloadOptionsDto {
    DownloadOptionsDto {
        quality: options.quality.as_str(),
        format_id: options.format_id.clone().unwrap_or_default(),
        container: options
            .container
            .map(|value| value.as_str().to_string())
            .unwrap_or_default(),
        audio_format: options.audio_format.as_str().to_string(),
        write_subs: options.write_subs,
        sub_languages: options.sub_languages.clone(),
        embed_subs: options.embed_subs,
        write_thumbnail: options.write_thumbnail,
        embed_thumbnail: options.embed_thumbnail,
        embed_metadata: options.embed_metadata,
        embed_chapters: options.embed_chapters,
        sponsorblock: match options.sponsorblock {
            watermelon_domain::SponsorBlockMode::Disabled => "disabled",
            watermelon_domain::SponsorBlockMode::Mark => "mark",
            watermelon_domain::SponsorBlockMode::Remove => "remove",
        }
        .to_string(),
        rate_limit_kib: options.rate_limit_kib.unwrap_or(0),
        has_rate_limit: options.rate_limit_kib.is_some(),
        retries: options.retries,
        concurrent_fragments: options.concurrent_fragments,
        aria2c_enabled: options.aria2c.enabled,
        aria2c_connections: options.aria2c.connections,
        aria2c_split: options.aria2c.split,
        aria2c_min_split_size_mb: options.aria2c.min_split_size_mb,
    }
}

pub fn options_from_dto(
    dto: &DownloadOptionsDto,
) -> Result<DownloadOptions, watermelon_domain::DomainError> {
    let quality = if dto.quality.trim().is_empty() {
        Quality::Best
    } else {
        Quality::parse(dto.quality.trim()).ok_or_else(|| invalid_option("quality", &dto.quality))?
    };
    let container = if dto.container.trim().is_empty() {
        None
    } else {
        Some(
            watermelon_domain::Container::parse(dto.container.trim())
                .ok_or_else(|| invalid_option("container", &dto.container))?,
        )
    };
    let audio_format = if dto.audio_format.trim().is_empty() {
        AudioFormat::default()
    } else {
        AudioFormat::parse(dto.audio_format.trim())
            .ok_or_else(|| invalid_option("audio_format", &dto.audio_format))?
    };
    let sponsorblock = match dto.sponsorblock.trim() {
        "" | "disabled" => watermelon_domain::SponsorBlockMode::Disabled,
        "mark" => watermelon_domain::SponsorBlockMode::Mark,
        "remove" => watermelon_domain::SponsorBlockMode::Remove,
        other => return Err(invalid_option("sponsorblock", other)),
    };
    Ok(DownloadOptions {
        quality,
        format_id: if dto.format_id.is_empty() {
            None
        } else {
            Some(dto.format_id.clone())
        },
        container,
        audio_format,
        write_subs: dto.write_subs,
        sub_languages: if dto.sub_languages.is_empty() {
            vec!["en".to_string()]
        } else {
            dto.sub_languages.clone()
        },
        embed_subs: dto.embed_subs,
        write_thumbnail: dto.write_thumbnail,
        embed_thumbnail: dto.embed_thumbnail,
        embed_metadata: dto.embed_metadata,
        embed_chapters: dto.embed_chapters,
        sponsorblock,
        rate_limit_kib: if dto.has_rate_limit {
            Some(dto.rate_limit_kib)
        } else {
            None
        },
        retries: dto.retries,
        concurrent_fragments: dto.concurrent_fragments.max(1),
        aria2c: watermelon_domain::Aria2cOptions {
            enabled: dto.aria2c_enabled,
            connections: dto.aria2c_connections.max(1),
            split: dto.aria2c_split.max(1),
            min_split_size_mb: dto.aria2c_min_split_size_mb.max(1),
        },
    })
}

fn invalid_option(field: &str, value: &str) -> watermelon_domain::DomainError {
    watermelon_domain::DomainError::InvalidOption {
        field: field.to_string(),
        reason: format!("unknown value `{value}`"),
    }
}

pub fn job_to_dto(job: &Job, progress: Option<&JobProgress>) -> JobDto {
    JobDto {
        id: job.id.to_string(),
        source: job.source.display(),
        engine_id: job.engine_id.as_str().to_string(),
        title: job.title.clone(),
        state: job.state.as_str().to_string(),
        options: Some(options_to_dto(&job.options)),
        manifest_total: job.manifest_total,
        materialized_count: job.materialized_count,
        created_at: job.created_at.to_rfc3339(),
        updated_at: job.updated_at.to_rfc3339(),
        error: job.error.as_ref().map(error_to_dto),
        completed_tasks: progress.map(|value| value.completed_tasks).unwrap_or(0),
        failed_tasks: progress.map(|value| value.failed_tasks).unwrap_or(0),
        progress: progress.map(job_progress_to_dto),
    }
}

/// Wire form of the choices a new job accepts.
pub fn options_catalog_to_dto() -> DownloadOptionsCatalogDto {
    DownloadOptionsCatalogDto {
        audio_formats: AudioFormat::ALL
            .iter()
            .map(|value| value.as_str().to_string())
            .collect(),
        default_audio_format: AudioFormat::default().as_str().to_string(),
        video_heights: Quality::COMMON_HEIGHTS.to_vec(),
    }
}

pub fn task_to_dto(
    task: &Task,
    size_bytes: u64,
    preview: &PreviewState,
    library_entry_id: Option<LibraryEntryId>,
) -> TaskDto {
    let (thumbnail_path, preview_ready) = match preview {
        PreviewState::Ready(path) => (path.to_string_lossy().to_string(), true),
        PreviewState::Missing => (String::new(), true),
        PreviewState::Pending => (String::new(), false),
    };
    TaskDto {
        id: task.id.to_string(),
        job_id: task.job_id.to_string(),
        index: task.index,
        title: task.title.clone(),
        uploader: task.uploader.clone().unwrap_or_default(),
        url: task.url.clone(),
        host: task.host.clone(),
        state: task.state.as_str().to_string(),
        attempts: task.attempts,
        created_at: task.created_at.to_rfc3339(),
        updated_at: task.updated_at.to_rfc3339(),
        error: task.error.as_ref().map(error_to_dto),
        size_bytes,
        thumbnail_path,
        preview_ready,
        library_entry_id: library_entry_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        primary_path: String::new(),
    }
}

pub fn task_progress_to_dto(progress: &TaskProgress) -> TaskProgressDto {
    TaskProgressDto {
        task_id: progress.task_id.to_string(),
        job_id: progress.job_id.to_string(),
        phase: progress.phase.as_str().to_string(),
        item_index: progress.item_index,
        item_count: progress.item_count,
        downloaded_bytes: progress.downloaded_bytes.unwrap_or(0),
        total_bytes: progress.total_bytes.unwrap_or(0),
        has_total: progress.total_bytes.is_some(),
        total_is_estimate: progress.total_is_estimate,
        speed_bytes_per_second: progress.speed_bytes_per_second.unwrap_or(0),
        eta_seconds: progress.eta_seconds.unwrap_or(0),
        has_eta: progress.eta_seconds.is_some(),
        message: progress.message.clone().unwrap_or_default(),
    }
}

pub fn job_progress_to_dto(progress: &JobProgress) -> JobProgressDto {
    JobProgressDto {
        job_id: progress.job_id.to_string(),
        completed_tasks: progress.completed_tasks,
        failed_tasks: progress.failed_tasks,
        total_tasks: progress.total_tasks,
        downloaded_bytes: progress.downloaded_bytes,
        total_bytes: progress.total_bytes,
        speed_bytes_per_second: progress.speed_bytes_per_second,
        eta_seconds: progress.eta_seconds.unwrap_or(0),
        has_eta: progress.eta_seconds.is_some(),
    }
}

/// Output folder of every known root, keyed by the root an artifact belongs to.
///
/// A library entry can hold artifacts from different folders: the output folder
/// may change between downloads and an old record keeps the root it was written
/// to. Resolving a path therefore needs the root of that artifact, not the root
/// of the entry.
pub type OutputRootPaths = HashMap<OutputRootId, std::path::PathBuf>;

pub fn library_entry_to_dto(
    entry: &LibraryEntry,
    roots: Option<&OutputRootPaths>,
) -> LibraryEntryDto {
    let artifacts = entry
        .artifacts
        .iter()
        .map(|artifact| artifact_to_dto(artifact, roots))
        .collect();
    LibraryEntryDto {
        id: entry.id.to_string(),
        task_id: entry.task_id.to_string(),
        source_url: entry.source_url.clone(),
        engine_id: entry.engine_id.as_str().to_string(),
        title: entry.title.clone(),
        uploader: entry.uploader.clone().unwrap_or_default(),
        duration_seconds: entry.duration_seconds.unwrap_or(0),
        has_duration: entry.duration_seconds.is_some(),
        created_at: entry.created_at.to_rfc3339(),
        artifacts,
        thumbnail_path: entry
            .thumbnail
            .as_ref()
            .map(|path| path.as_str().to_string())
            .unwrap_or_default(),
    }
}

fn artifact_to_dto(artifact: &Artifact, roots: Option<&OutputRootPaths>) -> ArtifactDto {
    ArtifactDto {
        id: artifact.id.to_string(),
        kind: artifact.kind.as_str().to_string(),
        relative_path: artifact.relative_path.as_str().to_string(),
        size_bytes: artifact.size_bytes,
        absolute_path: roots
            .and_then(|roots| roots.get(&artifact.root_id))
            .map(|root| {
                root.join(artifact.relative_path.to_path_buf())
                    .to_string_lossy()
                    .to_string()
            })
            .unwrap_or_default(),
    }
}

pub fn settings_to_dto(settings: &AppSettings) -> SettingsDto {
    SettingsDto {
        autostart: settings.autostart,
        theme: settings.theme.as_str().to_string(),
        language: settings.language.as_str().to_string(),
        network: Some(network_to_dto(&settings.network)),
        quick_download_height: settings.quick_download.height,
        quick_download_height_cap: settings.quick_download.height_cap,
        quick_download_remove_ads: settings.quick_download.remove_ads,
        quick_download_audio_only: settings.quick_download.audio_only,
        quick_download_audio_format: settings.quick_download.audio_format.as_str().to_string(),
    }
}

pub fn network_to_dto(network: &NetworkSettings) -> NetworkSettingsDto {
    NetworkSettingsDto {
        proxy: Some(proxy_settings_to_dto(&network.proxy)),
        cookie_mode: network.cookies.mode.as_str().to_string(),
        cookie_jar_id: network
            .cookies
            .jar_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        impersonate: network.impersonate.clone().unwrap_or_default(),
    }
}

fn proxy_settings_to_dto(proxy: &ProxySettings) -> NetworkProxyDto {
    let endpoint = proxy.endpoint.as_ref();
    NetworkProxyDto {
        mode: proxy.mode.as_str().to_string(),
        scheme: endpoint
            .map(|endpoint| endpoint.scheme.as_str().to_string())
            .unwrap_or_default(),
        host: endpoint
            .map(|endpoint| endpoint.host.clone())
            .unwrap_or_default(),
        port: endpoint.map(|endpoint| endpoint.port as u32).unwrap_or(0),
        username: endpoint
            .and_then(|endpoint| endpoint.username.clone())
            .unwrap_or_default(),
        has_password: endpoint
            .map(|endpoint| endpoint.has_password)
            .unwrap_or(false),
        bypass: proxy.bypass.clone(),
    }
}

pub fn network_from_dto(dto: &NetworkSettingsDto) -> NetworkSettings {
    let proxy_dto = dto.proxy.as_ref();
    let mode = proxy_dto
        .and_then(|proxy| ProxyMode::parse(&proxy.mode))
        .unwrap_or_default();
    let bypass = proxy_dto
        .map(|proxy| {
            proxy
                .bypass
                .iter()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect()
        })
        .unwrap_or_default();
    NetworkSettings {
        proxy: ProxySettings {
            mode,
            endpoint: proxy_dto.and_then(proxy_endpoint_from_dto),
            bypass,
        },
        cookies: CookieSettings {
            mode: CookieMode::parse(&dto.cookie_mode).unwrap_or_default(),
            jar_id: dto.cookie_jar_id.parse().ok(),
        },
        impersonate: if dto.impersonate.trim().is_empty() {
            None
        } else {
            Some(dto.impersonate.trim().to_string())
        },
    }
}

/// Builds a proxy endpoint from wire fields, regardless of the mode.
pub fn proxy_endpoint_from_dto(dto: &NetworkProxyDto) -> Option<ProxyEndpoint> {
    let host = dto.host.trim();
    if host.is_empty() || dto.port == 0 || dto.port > u16::MAX as u32 {
        return None;
    }
    Some(ProxyEndpoint {
        scheme: ProxyScheme::parse(&dto.scheme).unwrap_or(ProxyScheme::Http),
        host: host.to_string(),
        port: dto.port as u16,
        username: if dto.username.trim().is_empty() {
            None
        } else {
            Some(dto.username.trim().to_string())
        },
        has_password: dto.has_password,
    })
}

pub fn proxy_test_to_dto(test: &ProxyTest) -> NetworkTestDto {
    NetworkTestDto {
        ok: test.ok,
        latency_ms: test.latency_ms,
        status: test.status.map(u32::from).unwrap_or(0),
        has_status: test.status.is_some(),
        error: test.error.clone().unwrap_or_default(),
    }
}

pub fn cookie_jar_to_dto(jar: &CookieJar, active: bool, usable: bool) -> CookieJarDto {
    CookieJarDto {
        id: jar.id.to_string(),
        source: jar.source.describe(),
        domains: jar.domains.clone(),
        cookie_count: jar.cookie_count,
        collected_at: jar.collected_at.to_rfc3339(),
        expires_at: jar
            .expires_at
            .map(|value| value.to_rfc3339())
            .unwrap_or_default(),
        has_expires_at: jar.expires_at.is_some(),
        active,
        usable,
    }
}

/// Applies a partial settings update to the stored configuration.
///
/// Only fields present in the patch are replaced. Values the settings page does
/// not own, such as the toolchain retention count and the default output root,
/// stay untouched even when two clients save at the same time. The proxy and
/// cookie blocks are independent, so changing the theme never rewrites the
/// network selection.
pub fn apply_settings_patch(
    settings: &mut AppSettings,
    patch: &SettingsPatch,
) -> Result<(), watermelon_domain::DomainError> {
    if let Some(value) = patch.autostart {
        settings.autostart = value;
    }
    if let Some(value) = &patch.theme {
        settings.theme = ThemeMode::parse(value).ok_or_else(|| {
            watermelon_domain::DomainError::InvalidOption {
                field: "theme".to_string(),
                reason: format!("unknown theme `{value}`"),
            }
        })?;
    }
    if let Some(value) = &patch.language {
        settings.language = Language::parse(value).ok_or_else(|| {
            watermelon_domain::DomainError::InvalidOption {
                field: "language".to_string(),
                reason: format!("unknown language `{value}`"),
            }
        })?;
    }
    if let Some(value) = &patch.proxy {
        settings.network.proxy = proxy_settings_from_patch(value, &settings.network.proxy);
    }
    if let Some(value) = &patch.cookies {
        settings.network.cookies = cookie_settings_from_patch(value, &settings.network.cookies);
    }
    if let Some(value) = &patch.impersonate {
        let trimmed = value.trim();
        settings.network.impersonate = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(value) = patch.quick_download_height {
        settings.quick_download.height = value;
    }
    if let Some(value) = patch.quick_download_height_cap {
        settings.quick_download.height_cap = value;
    }
    if let Some(value) = patch.quick_download_remove_ads {
        settings.quick_download.remove_ads = value;
    }
    if let Some(value) = patch.quick_download_audio_only {
        settings.quick_download.audio_only = value;
    }
    if let Some(value) = &patch.quick_download_audio_format {
        settings.quick_download.audio_format = AudioFormat::parse(value).ok_or_else(|| {
            watermelon_domain::DomainError::InvalidOption {
                field: "quick_download.audio_format".to_string(),
                reason: format!("unknown audio format `{value}`"),
            }
        })?;
    }
    settings.validate()
}

/// Rebuilds the proxy block from a patch.
///
/// The patch carries the full address, so an empty host disables the endpoint
/// while the mode keeps the user's intent. Turning the switch off keeps the
/// previous endpoint and bypass list, so turning it on again restores them.
fn proxy_settings_from_patch(patch: &NetworkProxyPatch, previous: &ProxySettings) -> ProxySettings {
    let mode = if patch.enabled {
        ProxyMode::Manual
    } else {
        ProxyMode::Disabled
    };
    if !patch.enabled {
        return ProxySettings {
            mode,
            endpoint: previous.endpoint.clone(),
            bypass: previous.bypass.clone(),
        };
    }
    let bypass = patch
        .bypass
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    ProxySettings {
        mode,
        endpoint: proxy_endpoint_from_patch(patch),
        bypass,
    }
}

/// Builds a proxy endpoint from the fields of a patch.
fn proxy_endpoint_from_patch(patch: &NetworkProxyPatch) -> Option<ProxyEndpoint> {
    let host = patch.host.trim();
    if host.is_empty() || patch.port == 0 || patch.port > u16::MAX as u32 {
        return None;
    }
    Some(ProxyEndpoint {
        scheme: ProxyScheme::parse(&patch.scheme).unwrap_or(ProxyScheme::Http),
        host: host.to_string(),
        port: patch.port as u16,
        username: if patch.username.trim().is_empty() {
            None
        } else {
            Some(patch.username.trim().to_string())
        },
        has_password: false,
    })
}

/// Builds the cookie selection from a patch.
///
/// The switch expresses intent and the selection is independent state: turning
/// cookies off keeps the selected jar, so turning them on again restores the
/// previous configuration. An explicit non-empty jar id replaces the selection.
fn cookie_settings_from_patch(
    patch: &CookieSelectionPatch,
    previous: &CookieSettings,
) -> CookieSettings {
    let jar_id = if patch.jar_id.trim().is_empty() {
        previous.jar_id
    } else {
        patch.jar_id.parse().ok()
    };
    CookieSettings {
        mode: if patch.enabled {
            CookieMode::Jar
        } else {
            CookieMode::Disabled
        },
        jar_id,
    }
}

pub fn profile_to_dto(profile: &Profile) -> ProfileDto {
    ProfileDto {
        id: profile.id.to_string(),
        name: profile.name.clone(),
        is_default: profile.is_default,
        options: Some(options_to_dto(&profile.options)),
        naming: Some(naming_to_dto(&profile.naming)),
    }
}

pub fn naming_to_dto(naming: &NamingTemplates) -> NamingTemplatesDto {
    NamingTemplatesDto {
        video: naming.video.clone(),
        audio: naming.audio.clone(),
        gallery: naming.gallery.clone(),
    }
}

pub fn naming_from_dto(dto: &NamingTemplatesDto) -> NamingTemplates {
    NamingTemplates {
        video: dto.video.clone(),
        audio: dto.audio.clone(),
        gallery: dto.gallery.clone(),
    }
}

pub fn toolchain_to_dto(record: &ToolchainRecord, capabilities: &[String]) -> ToolchainDto {
    ToolchainDto {
        set_id: record.set_id.clone(),
        installed_at: record.installed_at.to_rfc3339(),
        active: record.active,
        health: record.health.clone(),
        components: record
            .components
            .iter()
            .map(|component| ToolchainComponentDto {
                component_id: component.component_id.clone(),
                version: component.version.clone(),
                path: component.path.clone(),
                license: component.license.clone(),
                source_url: component.source_url.clone(),
            })
            .collect(),
        capabilities: capabilities.to_vec(),
    }
}

pub fn media_item_to_dto(item: &MediaItem) -> ProbeItemDto {
    ProbeItemDto {
        index: item.index,
        source_id: item.source_id.clone(),
        url: item.url.clone(),
        title: item.title.clone(),
        uploader: item.uploader.clone().unwrap_or_default(),
        duration_seconds: item.duration_seconds.unwrap_or(0),
        has_duration: item.duration_seconds.is_some(),
        thumbnail_url: item.thumbnail_url.clone().unwrap_or_default(),
        already_downloaded: item.already_downloaded,
        video_heights: item.video_heights.clone(),
    }
}

pub fn probe_event_to_dto(event: ProbeEvent) -> ProbeEventDto {
    match event {
        ProbeEvent::Progress {
            probe_id,
            received,
            total_hint,
        } => ProbeEventDto {
            probe_id: probe_id.to_string(),
            kind: Some(probe_event_dto::Kind::Progress(ProbeProgressEventDto {
                received,
                total_hint: total_hint.unwrap_or(0),
                has_total_hint: total_hint.is_some(),
            })),
        },
        ProbeEvent::Item {
            probe_id,
            item,
            received,
            total_hint,
        } => ProbeEventDto {
            probe_id: probe_id.to_string(),
            kind: Some(probe_event_dto::Kind::Item(ProbeItemEventDto {
                item: Some(media_item_to_dto(&item)),
                received,
                total_hint: total_hint.unwrap_or(0),
                has_total_hint: total_hint.is_some(),
            })),
        },
        ProbeEvent::Finished {
            probe_id,
            title,
            total,
            truncated,
            error,
        } => ProbeEventDto {
            probe_id: probe_id.to_string(),
            kind: Some(probe_event_dto::Kind::Finished(ProbeFinishedEventDto {
                title,
                total,
                truncated,
                error: error.map(|warning| ErrorDto {
                    code: warning.code,
                    message: warning.message,
                    trace_id: String::new(),
                    parameters: Vec::new(),
                }),
            })),
        },
    }
}

pub fn logs_to_dto(lines: Vec<String>) -> LogsDto {
    LogsDto { lines }
}

/// Wire form of the combined update status.
pub fn update_status_to_dto(status: &UpdateStatus) -> UpdateStatusDto {
    UpdateStatusDto {
        state: status.state.as_str().to_string(),
        application: Some(UpdateApplicationDto {
            current_version: status.application.current_version.clone(),
            available_version: status.application.available_version.clone(),
            notes: status.application.notes.clone(),
            update_available: status.application.update_available,
            downloaded_bytes: status.application.downloaded_bytes,
            total_bytes: status.application.total_bytes,
            has_progress: status.application.has_progress,
            error: status.application.error.clone(),
        }),
        toolchain: Some(UpdateToolchainDto {
            installed: status.toolchain.installed,
            update_available: status.toolchain.update_available,
            changed_components: status.toolchain.changed_components.clone(),
            set_id: status.toolchain.set_id.clone(),
            error: status.toolchain.error.clone(),
        }),
        error: status.error.clone(),
        restart_pending: status.restart_pending,
        restart_error: status.restart_error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use watermelon_ipc::proto::DownloadOptionsDto;

    #[test]
    fn an_empty_dto_maps_to_the_defaults() {
        let options = options_from_dto(&DownloadOptionsDto::default()).expect("options");
        assert_eq!(options.quality, Quality::Best);
        assert_eq!(options.audio_format, AudioFormat::default());
        assert_eq!(options.container, None);
        assert_eq!(
            options.sponsorblock,
            watermelon_domain::SponsorBlockMode::Disabled
        );
    }

    #[test]
    fn an_unknown_quality_is_rejected() {
        let dto = DownloadOptionsDto {
            quality: "bogus".to_string(),
            ..DownloadOptionsDto::default()
        };
        assert!(options_from_dto(&dto).is_err());
    }

    #[test]
    fn an_unknown_audio_format_is_rejected() {
        let dto = DownloadOptionsDto {
            audio_format: "aac".to_string(),
            ..DownloadOptionsDto::default()
        };
        assert!(options_from_dto(&dto).is_err());
    }

    #[test]
    fn a_known_height_is_preserved() {
        let dto = DownloadOptionsDto {
            quality: "720p".to_string(),
            ..DownloadOptionsDto::default()
        };
        assert_eq!(
            options_from_dto(&dto).expect("options").quality,
            Quality::Height(720)
        );
    }
}
