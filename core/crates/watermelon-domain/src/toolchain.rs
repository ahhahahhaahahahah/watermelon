//! Installed toolchain records.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolchainComponentRecord {
    pub component_id: String,
    pub version: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolchainRecord {
    pub set_id: String,
    pub manifest_json: String,
    pub installed_at: DateTime<Utc>,
    pub active: bool,
    pub health: String,
    pub components: Vec<ToolchainComponentRecord>,
}
