//! Engine descriptor.
//!
//! The descriptor declares what an engine can do and which toolchain
//! capabilities it needs. The core uses it for preflight and the UI uses it to
//! hide options that cannot work.

use watermelon_domain::{Capability, EngineId};

#[derive(Debug, Clone)]
pub struct EngineDescriptor {
    pub id: EngineId,
    pub display_name: String,
    pub adapter_version: String,
    pub min_tool_version: String,
    pub tested_tool_version: String,
    pub required_capabilities: Vec<Capability>,
    pub optional_capabilities: Vec<Capability>,
    pub supports_probe: bool,
    pub supports_search: bool,
    pub supports_playlists: bool,
    pub supports_subtitles: bool,
    pub supports_thumbnails: bool,
    pub supports_audio_extraction: bool,
    pub supports_live: bool,
    pub supports_cookies: bool,
    pub supports_resume: bool,
}
