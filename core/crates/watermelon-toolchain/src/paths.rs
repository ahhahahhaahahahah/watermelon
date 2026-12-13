//! Toolchain directory layout.
//!
//! Each set lives in its own directory. The layout is computed from the data
//! directory and the set id; nothing is discovered by scanning.

use std::path::{Path, PathBuf};

use watermelon_domain::CapabilitySet;
use watermelon_engine_api::ToolchainPaths;

pub struct ToolchainLayout {
    root: PathBuf,
}

impl ToolchainLayout {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("toolchain"),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn set_dir(&self, set_id: &str) -> PathBuf {
        self.root.join(set_id)
    }

    pub fn download_dir(&self, set_id: &str) -> PathBuf {
        self.set_dir(set_id).join("download")
    }

    /// Scratch directory for one resolution pass.
    ///
    /// Resolution downloads the Python archive and resolves wheels before the
    /// content fingerprint is known, so the artifacts cannot live in the set
    /// directory yet. The directory is cleared at the start of every pass.
    pub fn work_dir(&self) -> PathBuf {
        self.root.join(".work")
    }

    pub fn component_dir(&self, set_id: &str, component_id: &str) -> PathBuf {
        self.set_dir(set_id).join("components").join(component_id)
    }

    pub fn venv_dir(&self, set_id: &str) -> PathBuf {
        self.set_dir(set_id).join("venv")
    }

    pub fn manifest_path(&self, set_id: &str) -> PathBuf {
        self.set_dir(set_id).join("manifest.json")
    }

    /// Removes a set directory after it has been deactivated.
    pub fn remove_set(&self, set_id: &str) -> std::io::Result<()> {
        let directory = self.set_dir(set_id);
        if directory.exists() {
            std::fs::remove_dir_all(directory)?;
        }
        Ok(())
    }

    /// Lists installed set directories.
    pub fn installed_sets(&self) -> std::io::Result<Vec<String>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    // The scratch directory is not an installed set.
                    if name.starts_with('.') {
                        continue;
                    }
                    result.push(name.to_string());
                }
            }
        }
        Ok(result)
    }
}

/// Resolves the engine-facing paths for an installed set.
pub struct ToolchainPathsResolver {
    layout: ToolchainLayout,
}

impl ToolchainPathsResolver {
    pub fn new(layout: ToolchainLayout) -> Self {
        Self { layout }
    }

    pub fn resolve(
        &self,
        set_id: &str,
        manifest: &crate::manifest::ToolchainManifest,
    ) -> Option<(ToolchainPaths, CapabilitySet)> {
        let set_dir = self.layout.set_dir(set_id);
        if !set_dir.exists() {
            return None;
        }

        let python_component = manifest.component(crate::manifest::ComponentRole::Python)?;
        let ffmpeg_component = manifest.component(crate::manifest::ComponentRole::Ffmpeg)?;

        let python_dir = self.layout.component_dir(set_id, &python_component.id);
        let ffmpeg_component_dir = self.layout.component_dir(set_id, &ffmpeg_component.id);

        let python = python_dir.join(&python_component.executable);
        let ffmpeg = ffmpeg_component_dir.join(&ffmpeg_component.executable);
        // The executable may live in a subdirectory of the component archive.
        // The working directory for the engine and the lookup path for ffprobe
        // must be the directory that actually contains the binaries.
        let ffmpeg_dir = ffmpeg
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| ffmpeg_component_dir.clone());
        let ffprobe = ffmpeg_dir.join("ffprobe.exe");
        let venv_python = self
            .layout
            .venv_dir(set_id)
            .join("Scripts")
            .join("python.exe");

        if !python.exists() || !ffmpeg.exists() || !venv_python.exists() {
            return None;
        }

        let mut bin_dirs = vec![ffmpeg_dir.clone()];
        let mut capabilities = CapabilitySet::new();
        capabilities.insert(watermelon_domain::Capability::Python);
        capabilities.insert(watermelon_domain::Capability::Ffmpeg);
        if ffprobe.exists() {
            capabilities.insert(watermelon_domain::Capability::Ffprobe);
        }

        let deno = manifest
            .component(crate::manifest::ComponentRole::Deno)
            .map(|component| {
                let directory = self.layout.component_dir(set_id, &component.id);
                (directory.join(&component.executable), directory)
            });
        if let Some((path, directory)) = &deno {
            if path.exists() {
                bin_dirs.push(directory.clone());
                capabilities.insert(watermelon_domain::Capability::Deno);
            }
        }

        let aria2c = manifest
            .component(crate::manifest::ComponentRole::Aria2c)
            .map(|component| {
                let directory = self.layout.component_dir(set_id, &component.id);
                (directory.join(&component.executable), directory)
            });
        if let Some((path, directory)) = &aria2c {
            if path.exists() {
                bin_dirs.push(directory.clone());
                capabilities.insert(watermelon_domain::Capability::Aria2c);
            }
        }

        for package in &manifest.python_packages {
            match package.id.as_str() {
                "yt-dlp" => {
                    capabilities.insert(watermelon_domain::Capability::YtDlp);
                }
                "curl_cffi" => {
                    capabilities.insert(watermelon_domain::Capability::CurlCffi);
                }
                "mutagen" => {
                    capabilities.insert(watermelon_domain::Capability::Mutagen);
                }
                "yt-dlp-ejs" => {
                    capabilities.insert(watermelon_domain::Capability::Ejs);
                }
                _ => {}
            }
        }

        Some((
            ToolchainPaths {
                set_id: set_id.to_string(),
                python,
                venv_python,
                ffmpeg,
                ffprobe,
                ffmpeg_dir,
                deno: deno.map(|(path, _)| path),
                aria2c: aria2c.map(|(path, _)| path),
                bin_dirs,
            },
            capabilities,
        ))
    }
}
