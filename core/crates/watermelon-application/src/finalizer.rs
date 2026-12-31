//! Finalization of downloaded files.
//!
//! Staging lives inside the output root, so a move never crosses a volume. The
//! finalizer scans staging, classifies files, renders names, writes a journal,
//! moves files, records artifacts and only then removes staging. A crash at any
//! point leaves a journal that can be replayed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use thiserror::Error;
use watermelon_domain::{
    render_path, Artifact, ArtifactKind, DomainError, EngineId, LibraryEntry, NamingTemplates,
    SafeRelativePath, Task, TemplateContext,
};
use watermelon_ports::{
    FileSystem, FinalizeMove, FinalizePlan, FinalizeStore, FsError, LibraryStore, LogEntry,
    LogLevel, Logger, StoreError,
};

#[derive(Debug, Error)]
pub enum FinalizeError {
    #[error("no downloadable artifact was produced")]
    NoArtifacts,
    #[error("filesystem error: {0}")]
    Fs(#[from] FsError),
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("domain error: {0}")]
    Domain(#[from] DomainError),
}

pub struct FinalizeRequest {
    pub task: Task,
    pub engine_id: EngineId,
    pub source_url: String,
    pub output_root: PathBuf,
    pub root_id: watermelon_domain::OutputRootId,
    pub staging: PathBuf,
    pub templates: NamingTemplates,
}

#[derive(Deserialize, Default)]
struct InfoMetadata {
    id: Option<String>,
    title: Option<String>,
    uploader: Option<String>,
    channel: Option<String>,
    artist: Option<String>,
    creator: Option<String>,
    album: Option<String>,
    track: Option<String>,
    release_date: Option<String>,
    upload_date: Option<String>,
    duration: Option<f64>,
}

pub struct Finalizer {
    fs: Arc<dyn FileSystem>,
    finalize_store: Arc<dyn FinalizeStore>,
    library_store: Arc<dyn LibraryStore>,
    logger: Arc<dyn Logger>,
    clock: Arc<dyn watermelon_ports::Clock>,
    /// Serializes finalization. Two tasks of the same title would otherwise
    /// both observe a free target name and the second move would replace the
    /// first file.
    write_lock: tokio::sync::Mutex<()>,
}

impl Finalizer {
    pub fn new(
        fs: Arc<dyn FileSystem>,
        finalize_store: Arc<dyn FinalizeStore>,
        library_store: Arc<dyn LibraryStore>,
        logger: Arc<dyn Logger>,
        clock: Arc<dyn watermelon_ports::Clock>,
    ) -> Self {
        Self {
            fs,
            finalize_store,
            library_store,
            logger,
            clock,
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Finalizes a completed task. Returns the library entry after all files
    /// have been moved and recorded.
    pub async fn finalize(&self, request: FinalizeRequest) -> Result<LibraryEntry, FinalizeError> {
        let _guard = self.write_lock.lock().await;
        let task = &request.task;

        if let Some(plan) = self.finalize_store.load_plan(task.id).await? {
            return self.finish_plan(plan, &request.staging).await;
        }

        let files = self.fs.list_files(&request.staging).await?;
        if files.is_empty() {
            return Err(FinalizeError::NoArtifacts);
        }
        let mut metadata = InfoMetadata::default();
        let mut content_files: Vec<watermelon_ports::FileEntry> = Vec::new();
        for entry in files {
            let name = entry
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.ends_with(".info.json") {
                if let Ok(raw) = self.fs.read_to_string(&entry.path, 16 * 1024 * 1024).await {
                    metadata = serde_json::from_str(&raw).unwrap_or_default();
                }
                let _ = self.fs.remove_file(&entry.path).await;
            } else {
                content_files.push(entry);
            }
        }

        if content_files.is_empty() {
            return Err(FinalizeError::NoArtifacts);
        }

        let primary_index = content_files
            .iter()
            .position(|entry| kind_of(&entry.path) == ArtifactKind::Video)
            .or_else(|| {
                content_files
                    .iter()
                    .position(|entry| kind_of(&entry.path) == ArtifactKind::Audio)
            })
            .unwrap_or(0);

        let primary = content_files.remove(primary_index);
        let primary_kind = kind_of(&primary.path);
        let primary_extension = primary
            .path
            .extension()
            .map(|extension| extension.to_string_lossy().to_string())
            .unwrap_or_else(|| "bin".to_string());
        let primary_source_stem = primary
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();

        let context = build_context(task, &metadata);
        let template = match primary_kind {
            ArtifactKind::Audio => &request.templates.audio,
            ArtifactKind::Video => &request.templates.video,
            _ => &request.templates.gallery,
        };

        let base = render_path(template, &context)?;
        let base = base.with_appended_extension(&primary_extension);

        let mut planned: HashSet<String> = HashSet::new();
        let primary_relative = self
            .resolve_collision(&request.output_root, &mut planned, &base)
            .await?;

        let now = self.clock.now();
        let entry_id = watermelon_domain::LibraryEntryId::new();
        let mut artifacts = Vec::with_capacity(content_files.len() + 1);
        let mut moves = Vec::with_capacity(content_files.len() + 1);

        artifacts.push(Artifact {
            id: watermelon_domain::ArtifactId::new(),
            library_entry_id: entry_id,
            task_id: task.id,
            root_id: request.root_id,
            kind: primary_kind,
            relative_path: primary_relative.clone(),
            size_bytes: primary.size,
            created_at: now,
        });
        moves.push(FinalizeMove {
            source: primary.path.clone(),
            target: request.output_root.join(primary_relative.to_path_buf()),
            moved: false,
        });

        let mut thumbnail_counter = 0u32;
        for entry in &content_files {
            let kind = kind_of(&entry.path);
            let extension = entry
                .path
                .extension()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| "bin".to_string());
            let relative = match kind {
                ArtifactKind::Subtitle => {
                    let language = subtitle_language(&entry.path, &primary_source_stem);
                    primary_relative.with_stem_suffix(&format!(".{language}"), &extension)
                }
                ArtifactKind::Thumbnail => {
                    thumbnail_counter += 1;
                    let suffix = if thumbnail_counter == 1 {
                        ".thumb".to_string()
                    } else {
                        format!(".thumb{thumbnail_counter}")
                    };
                    primary_relative.with_stem_suffix(&suffix, &extension)
                }
                ArtifactKind::Metadata => primary_relative.with_stem_suffix(".meta", &extension),
                _ => primary_relative.with_stem_suffix(&format!(".{}", kind.as_str()), &extension),
            };
            let relative = self
                .resolve_collision(&request.output_root, &mut planned, &relative)
                .await?;
            artifacts.push(Artifact {
                id: watermelon_domain::ArtifactId::new(),
                library_entry_id: entry_id,
                task_id: task.id,
                root_id: request.root_id,
                kind,
                relative_path: relative.clone(),
                size_bytes: entry.size,
                created_at: now,
            });
            moves.push(FinalizeMove {
                source: entry.path.clone(),
                target: request.output_root.join(relative.to_path_buf()),
                moved: false,
            });
        }

        let thumbnail = artifacts
            .iter()
            .find(|artifact| artifact.kind == ArtifactKind::Thumbnail)
            .map(|artifact| artifact.relative_path.clone());

        let entry = LibraryEntry {
            id: entry_id,
            task_id: task.id,
            source_url: request.source_url.clone(),
            source_key: format!("{}:{}", request.engine_id.as_str(), task.source_id),
            engine_id: request.engine_id.clone(),
            title: metadata
                .title
                .clone()
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| task.title.clone()),
            uploader: metadata
                .uploader
                .clone()
                .or_else(|| metadata.channel.clone())
                .or_else(|| task.uploader.clone()),
            duration_seconds: metadata
                .duration
                .filter(|value| *value >= 0.0)
                .map(|value| value.round() as u64),
            thumbnail,
            created_at: now,
            artifacts,
        };

        let plan = FinalizePlan {
            task_id: task.id,
            entry: entry.clone(),
            moves,
        };
        self.finalize_store.save_plan(&plan).await?;

        self.finish_plan(plan, &request.staging).await
    }

    /// Replays a journal left by a crash.
    pub async fn resume(
        &self,
        task: &Task,
        staging: &Path,
    ) -> Result<Option<LibraryEntry>, FinalizeError> {
        let _guard = self.write_lock.lock().await;
        let Some(plan) = self.finalize_store.load_plan(task.id).await? else {
            return Ok(None);
        };
        self.finish_plan(plan, staging).await.map(Some)
    }

    async fn finish_plan(
        &self,
        plan: FinalizePlan,
        staging: &Path,
    ) -> Result<LibraryEntry, FinalizeError> {
        let mut plan = plan;
        for item in &mut plan.moves {
            if item.moved {
                continue;
            }
            if let Some(parent) = item.target.parent() {
                self.fs.create_dir_all(parent).await?;
            }
            if self.fs.exists(&item.source).await {
                match self.fs.rename(&item.source, &item.target).await {
                    Ok(()) => {}
                    Err(_) if self.fs.exists(&item.target).await => {
                        // A file appeared at the target after the plan was
                        // written. Copying over it would destroy an unrelated
                        // download, so the plan is reported as broken.
                        return Err(FinalizeError::Fs(FsError::Io {
                            path: item.target.to_string_lossy().to_string(),
                            message: "target already exists".to_string(),
                        }));
                    }
                    Err(_) => {
                        self.fs.copy(&item.source, &item.target).await?;
                        self.fs.remove_file(&item.source).await?;
                    }
                }
            } else if !self.fs.exists(&item.target).await {
                // Both the source and the target are gone. Recording the entry
                // anyway would make the library point at a file that does not
                // exist, so the plan is reported as broken instead.
                return Err(FinalizeError::Fs(FsError::Io {
                    path: item.source.to_string_lossy().to_string(),
                    message: "the journal source and target are both missing".to_string(),
                }));
            }
            item.moved = true;
            self.finalize_store
                .mark_move_done(plan.task_id, &item.target.to_string_lossy())
                .await?;
        }

        if self.library_store.get(plan.entry.id).await?.is_none() {
            self.library_store.insert_entry(&plan.entry).await?;
            self.library_store
                .record_history(&plan.entry.source_key, plan.entry.id)
                .await?;
        }

        self.finalize_store.delete_plan(plan.task_id).await?;
        if let Err(error) = self.fs.remove_dir_all(staging).await {
            self.logger.log(
                LogEntry::new(
                    LogLevel::Warn,
                    "finalizer",
                    "staging cleanup failed after finalization",
                )
                .field("task_id", plan.task_id.to_string())
                .field("error", error.to_string()),
            );
        }

        Ok(plan.entry)
    }

    async fn resolve_collision(
        &self,
        output_root: &Path,
        planned: &mut HashSet<String>,
        base: &SafeRelativePath,
    ) -> Result<SafeRelativePath, FinalizeError> {
        for attempt in 0..1000u32 {
            let candidate = if attempt == 0 {
                base.clone()
            } else {
                base.with_suffix(&format!(" ({attempt})"))
            };
            // Windows compares file names without case. Two planned names that
            // differ only in case would otherwise both pass this check and the
            // second move would replace the first file.
            let key = candidate.as_str().to_lowercase();
            if planned.contains(&key) {
                continue;
            }
            if self
                .fs
                .exists(&output_root.join(candidate.to_path_buf()))
                .await
            {
                continue;
            }
            planned.insert(key);
            return Ok(candidate);
        }
        Err(FinalizeError::Domain(DomainError::UnsafePathComponent {
            component: base.as_str().to_string(),
        }))
    }
}

fn kind_of(path: &Path) -> ArtifactKind {
    path.extension()
        .map(|extension| ArtifactKind::from_extension(&extension.to_string_lossy()))
        .unwrap_or(ArtifactKind::Other)
}

fn subtitle_language(path: &Path, primary_stem: &str) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let without_extension = match name.rsplit_once('.') {
        Some((stem, _)) => stem.to_string(),
        None => name.clone(),
    };
    if !primary_stem.is_empty() {
        let prefix = format!("{primary_stem}.");
        if let Some(rest) = without_extension.strip_prefix(&prefix) {
            if !rest.is_empty() {
                return rest.replace('.', "-");
            }
        }
    }
    "und".to_string()
}

fn build_context(task: &Task, metadata: &InfoMetadata) -> TemplateContext {
    let uploader = metadata
        .uploader
        .clone()
        .or_else(|| metadata.channel.clone())
        .or_else(|| task.uploader.clone())
        .unwrap_or_default();
    let artist = metadata
        .artist
        .clone()
        .or_else(|| metadata.creator.clone())
        .unwrap_or_else(|| uploader.clone());
    let date = metadata
        .release_date
        .clone()
        .or_else(|| metadata.upload_date.clone())
        .unwrap_or_default();

    TemplateContext::new()
        .with(
            "title",
            metadata.title.clone().unwrap_or_else(|| task.title.clone()),
        )
        .with(
            "id",
            metadata
                .id
                .clone()
                .unwrap_or_else(|| task.source_id.clone()),
        )
        .with("uploader", uploader)
        .with("artist", artist)
        .with("album", metadata.album.clone().unwrap_or_default())
        .with("track", metadata.track.clone().unwrap_or_default())
        .with("date", date)
        .with_index(task.index + 1)
}
