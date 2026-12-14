//! Job entity.
//!
//! A job is a user operation: one source, one option and naming snapshot, one
//! manifest. It is not a library record and it does not own downloaded files.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::DomainError;
use crate::ids::{JobId, OutputRootId, ProfileId, ToolchainSetId};
use crate::naming::NamingTemplates;
use crate::options::DownloadOptions;
use crate::state::JobState;

const MAX_SEARCH_QUERY_LEN: usize = 512;
const MAX_SEARCH_LIMIT: u32 = 200;

/// Stable engine identifier, for example `yt-dlp`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EngineId(String);

impl EngineId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EngineId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
}

/// What the user asked to download.
///
/// A search is a first class source: the engine resolves it into a manifest of
/// items, and every task then carries the concrete item URL. A search query is
/// never stored as the library source URL, because it cannot be reopened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobSource {
    Url { url: String },
    Search { query: String, limit: u32 },
}

impl JobSource {
    pub fn validate(&self) -> Result<(), DomainError> {
        match self {
            Self::Url { url } => {
                let parsed = Url::parse(url).map_err(|error| DomainError::InvalidSourceUrl {
                    reason: error.to_string(),
                })?;
                if !matches!(parsed.scheme(), "http" | "https") {
                    return Err(DomainError::InvalidSourceUrl {
                        reason: "only http and https sources are supported".to_string(),
                    });
                }
                if parsed.host_str().is_none() {
                    return Err(DomainError::InvalidSourceUrl {
                        reason: "source has no host".to_string(),
                    });
                }
                // Credentials in a source URL would be stored in the library and
                // echoed by the engine on failure. The application never needs
                // them: authentication is handled by a cookie jar.
                if !parsed.username().is_empty() || parsed.password().is_some() {
                    return Err(DomainError::InvalidSourceUrl {
                        reason: "credentials in the source URL are not supported".to_string(),
                    });
                }
                Ok(())
            }
            Self::Search { query, limit } => {
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    return Err(DomainError::InvalidOption {
                        field: "search.query".to_string(),
                        reason: "query must not be empty".to_string(),
                    });
                }
                if trimmed.len() > MAX_SEARCH_QUERY_LEN {
                    return Err(DomainError::InvalidOption {
                        field: "search.query".to_string(),
                        reason: "query is too long".to_string(),
                    });
                }
                if *limit == 0 || *limit > MAX_SEARCH_LIMIT {
                    return Err(DomainError::InvalidOption {
                        field: "search.limit".to_string(),
                        reason: format!("limit must be between 1 and {MAX_SEARCH_LIMIT}"),
                    });
                }
                Ok(())
            }
        }
    }

    /// Concrete URL for a URL source.
    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Url { url } => Some(url),
            Self::Search { .. } => None,
        }
    }

    /// Human readable form. Used where a URL is not meaningful.
    pub fn display(&self) -> String {
        match self {
            Self::Url { url } => url.clone(),
            Self::Search { query, limit } => format!("search: {query} (up to {limit})"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub source: JobSource,
    pub engine_id: EngineId,
    pub toolchain_set_id: Option<ToolchainSetId>,
    pub profile_id: Option<ProfileId>,
    pub output_root_id: Option<OutputRootId>,
    pub title: String,
    pub state: JobState,
    pub options: DownloadOptions,
    /// Naming templates frozen when the job was created.
    pub naming: NamingTemplates,
    pub manifest_total: u64,
    pub materialized_count: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub error: Option<ErrorInfo>,
}

impl Job {
    /// Builds a ready job. Probing happens before this point.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source: JobSource,
        engine_id: EngineId,
        toolchain_set_id: Option<ToolchainSetId>,
        profile_id: Option<ProfileId>,
        output_root_id: Option<OutputRootId>,
        title: String,
        options: DownloadOptions,
        naming: NamingTemplates,
        manifest_total: u64,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            id: JobId::new(),
            source,
            engine_id,
            toolchain_set_id,
            profile_id,
            output_root_id,
            title,
            state: JobState::Ready,
            options,
            naming,
            manifest_total,
            materialized_count: 0,
            created_at: now,
            updated_at: now,
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_https_url_is_accepted() {
        let source = JobSource::Url {
            url: "https://example.com/watch?v=1".to_string(),
        };
        assert!(source.validate().is_ok());
    }

    #[test]
    fn a_url_with_credentials_is_rejected() {
        let source = JobSource::Url {
            url: "https://user:secret@example.com/watch?v=1".to_string(),
        };
        assert!(source.validate().is_err());
    }

    #[test]
    fn a_non_http_scheme_is_rejected() {
        let source = JobSource::Url {
            url: "file:///C:/video.mp4".to_string(),
        };
        assert!(source.validate().is_err());
    }

    #[test]
    fn search_bounds_are_enforced() {
        let empty = JobSource::Search {
            query: "  ".to_string(),
            limit: 10,
        };
        let too_many = JobSource::Search {
            query: "cats".to_string(),
            limit: MAX_SEARCH_LIMIT + 1,
        };
        assert!(empty.validate().is_err());
        assert!(too_many.validate().is_err());
    }
}
