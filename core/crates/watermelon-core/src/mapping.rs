//! Domain to protocol mapping.
//!
//! The UI never sees domain types. Every field is converted explicitly, so a
//! domain change cannot silently alter the wire format.

use std::collections::BTreeMap;

use watermelon_domain::{
    AppSettings, Artifact, CookieJar, CookieMode, CookieSettings, DownloadOptions, Job,
    JobManifest, JobProgress, LibraryEntry, MediaItem, NamingTemplates, NetworkSettings, Profile,
    ProxyEndpoint, ProxyMode, ProxyScheme, ProxySettings, Task, TaskProgress, ToolchainRecord,
};
use watermelon_ipc::proto::{
    probe_event_dto, ArtifactDto, CookieJarDto, DownloadOptionsDto, ErrorDto, JobDto,
    JobProgressDto, LibraryEntryDto, LogsDto, NamingTemplatesDto, NetworkProxyDto,
    NetworkSettingsDto, NetworkTestDto, ProbeEventDto, ProbeFinishedEventDto, ProbeItemDto,
    ProbeItemEventDto, ProbeProgressEventDto, ProfileDto, SettingsDto, TaskDto, TaskProgressDto,
    ToolchainComponentDto, ToolchainDto,
};
use watermelon_ports::{ProbeEvent, ProxyTest};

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
        format_preset: options.format_preset.as_str().to_string(),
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
        output_root_id: options
            .output_root_id
            .map(|value| value.to_string())
            .unwrap_or_default(),
    }
}

pub fn options_from_dto(dto: &DownloadOptionsDto) -> DownloadOptions {
    DownloadOptions {
        format_preset: watermelon_domain::FormatPreset::parse(&dto.format_preset)
            .unwrap_or_default(),
        format_id: if dto.format_id.is_empty() {
            None
        } else {
            Some(dto.format_id.clone())
        },
        container: watermelon_domain::Container::parse(&dto.container),
        audio_format: watermelon_domain::AudioFormat::parse(&dto.audio_format).unwrap_or_default(),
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
        sponsorblock: match dto.sponsorblock.as_str() {
            "mark" => watermelon_domain::SponsorBlockMode::Mark,
            "remove" => watermelon_domain::SponsorBlockMode::Remove,
            _ => watermelon_domain::SponsorBlockMode::Disabled,
        },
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
        output_root_id: dto.output_root_id.parse().ok(),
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
    }
}

pub fn task_to_dto(task: &Task, size_bytes: u64) -> TaskDto {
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

pub fn library_entry_to_dto(
    entry: &LibraryEntry,
    absolute: Option<&std::path::Path>,
) -> LibraryEntryDto {
    let artifacts = entry
        .artifacts
        .iter()
        .map(|artifact| artifact_to_dto(artifact, absolute))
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

fn artifact_to_dto(artifact: &Artifact, absolute: Option<&std::path::Path>) -> ArtifactDto {
    ArtifactDto {
        id: artifact.id.to_string(),
        kind: artifact.kind.as_str().to_string(),
        relative_path: artifact.relative_path.as_str().to_string(),
        size_bytes: artifact.size_bytes,
        absolute_path: absolute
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
        max_concurrent_tasks: settings.max_concurrent_tasks,
        max_per_host: settings.max_per_host,
        materialize_window: settings.materialize_window,
        probe_max_items: settings.probe_max_items,
        notifications_enabled: settings.notifications_enabled,
        minimize_to_tray: settings.minimize_to_tray,
        autostart: settings.autostart,
        theme: match settings.theme {
            watermelon_domain::ThemeMode::System => "system",
            watermelon_domain::ThemeMode::Light => "light",
            watermelon_domain::ThemeMode::Dark => "dark",
        }
        .to_string(),
        language: match settings.language {
            watermelon_domain::Language::System => "system",
            watermelon_domain::Language::English => "english",
            watermelon_domain::Language::Russian => "russian",
        }
        .to_string(),
        toolchain_manifest_url: settings.toolchain_manifest_url.clone(),
        update_manifest_url: settings.update_manifest_url.clone(),
        check_updates_on_start: settings.check_updates_on_start,
        keep_toolchain_sets: settings.keep_toolchain_sets,
        log_retention_days: settings.log_retention_days,
        default_output_root_id: settings
            .default_output_root
            .map(|value| value.to_string())
            .unwrap_or_default(),
        network: Some(network_to_dto(&settings.network)),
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

pub fn cookie_jar_to_dto(jar: &CookieJar, active: bool) -> CookieJarDto {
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
    }
}

pub fn settings_from_dto(dto: &SettingsDto) -> AppSettings {
    AppSettings {
        max_concurrent_tasks: dto.max_concurrent_tasks.max(1),
        max_per_host: dto.max_per_host.max(1),
        materialize_window: dto.materialize_window.max(10),
        probe_max_items: dto.probe_max_items.max(100),
        notifications_enabled: dto.notifications_enabled,
        minimize_to_tray: dto.minimize_to_tray,
        autostart: dto.autostart,
        theme: match dto.theme.as_str() {
            "light" => watermelon_domain::ThemeMode::Light,
            "dark" => watermelon_domain::ThemeMode::Dark,
            _ => watermelon_domain::ThemeMode::System,
        },
        language: match dto.language.as_str() {
            "english" => watermelon_domain::Language::English,
            "russian" => watermelon_domain::Language::Russian,
            _ => watermelon_domain::Language::System,
        },
        toolchain_manifest_url: if dto.toolchain_manifest_url.is_empty() {
            AppSettings::default().toolchain_manifest_url
        } else {
            dto.toolchain_manifest_url.clone()
        },
        update_manifest_url: if dto.update_manifest_url.is_empty() {
            AppSettings::default().update_manifest_url
        } else {
            dto.update_manifest_url.clone()
        },
        check_updates_on_start: dto.check_updates_on_start,
        keep_toolchain_sets: dto.keep_toolchain_sets.max(1),
        log_retention_days: dto.log_retention_days.max(1),
        default_output_root: dto.default_output_root_id.parse().ok(),
        network: dto
            .network
            .as_ref()
            .map(network_from_dto)
            .unwrap_or_default(),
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

/// Converts a manifest to a map used by naming preview and diagnostics.
pub fn manifest_titles(manifest: &JobManifest) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    for item in &manifest.items {
        result.insert(item.index.to_string(), item.title.clone());
    }
    result
}
