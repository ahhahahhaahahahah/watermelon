//! HTTP port.
//!
//! Downloads are streamed to disk with a hard size limit and optional progress.
//! Hash verification happens in the caller so the port stays transport-only.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use thiserror::Error;

pub type DownloadProgress = Arc<dyn Fn(u64, u64) + Send + Sync>;

#[derive(Debug, Clone, Error)]
pub enum HttpError {
    #[error("request failed for {url}: {message}")]
    Request { url: String, message: String },
    #[error("response exceeded the allowed size for {url}")]
    TooLarge { url: String },
    #[error("http status {status} for {url}")]
    Status { url: String, status: u16 },
    #[error("io error while writing {path}: {message}")]
    Io { path: String, message: String },
}

#[async_trait]
pub trait HttpClient: Send + Sync {
    async fn get_text(&self, url: &str, max_bytes: u64) -> Result<String, HttpError>;
    async fn get_bytes(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError>;
    /// Returns the final URL after redirects, without downloading the body.
    ///
    /// Release channels use it to follow `releases/latest` to the tag page
    /// without the GitHub API, whose anonymous quota is shared per address.
    async fn final_url(&self, url: &str) -> Result<String, HttpError>;
    async fn download_to_file(
        &self,
        url: &str,
        destination: &Path,
        max_bytes: u64,
        progress: Option<DownloadProgress>,
    ) -> Result<u64, HttpError>;
}
