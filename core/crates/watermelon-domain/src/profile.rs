//! Download profiles.
//!
//! A profile is a named option and naming snapshot. Jobs copy the values at
//! creation time, so editing a profile never mutates a job that already exists.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::ProfileId;
use crate::naming::NamingTemplates;
use crate::options::DownloadOptions;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    pub is_default: bool,
    pub options: DownloadOptions,
    pub naming: NamingTemplates,
    pub created_at: DateTime<Utc>,
}

impl Profile {
    pub fn new(name: String, now: DateTime<Utc>) -> Self {
        Self {
            id: ProfileId::new(),
            name,
            is_default: false,
            options: DownloadOptions::default(),
            naming: NamingTemplates::default(),
            created_at: now,
        }
    }
}
