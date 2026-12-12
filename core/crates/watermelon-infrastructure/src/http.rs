//! HTTP client implementation.
//!
//! Every response has a hard size limit. Downloads stream to disk and never
//! buffer a whole artifact in memory.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use tokio::io::AsyncWriteExt;
use watermelon_ports::{DownloadProgress, HttpClient, HttpError};

pub struct ReqwestHttpClient {
    client: reqwest::Client,
}

impl ReqwestHttpClient {
    pub fn new() -> Result<Self, HttpError> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("Watermelon/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|error| HttpError::Request {
                url: "client".to_string(),
                message: error.to_string(),
            })?;
        Ok(Self { client })
    }

    async fn read_limited(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| HttpError::Request {
                url: url.to_string(),
                message: error.to_string(),
            })?;
        if !response.status().is_success() {
            return Err(HttpError::Status {
                url: url.to_string(),
                status: response.status().as_u16(),
            });
        }
        if let Some(length) = response.content_length() {
            if length > max_bytes {
                return Err(HttpError::TooLarge {
                    url: url.to_string(),
                });
            }
        }
        let mut buffer = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| HttpError::Request {
                url: url.to_string(),
                message: error.to_string(),
            })?;
            if buffer.len() as u64 + chunk.len() as u64 > max_bytes {
                return Err(HttpError::TooLarge {
                    url: url.to_string(),
                });
            }
            buffer.extend_from_slice(&chunk);
        }
        Ok(buffer)
    }
}

#[async_trait]
impl HttpClient for ReqwestHttpClient {
    async fn get_text(&self, url: &str, max_bytes: u64) -> Result<String, HttpError> {
        let bytes = self.read_limited(url, max_bytes).await?;
        String::from_utf8(bytes).map_err(|error| HttpError::Request {
            url: url.to_string(),
            message: error.to_string(),
        })
    }

    async fn get_bytes(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
        self.read_limited(url, max_bytes).await
    }

    async fn download_to_file(
        &self,
        url: &str,
        destination: &Path,
        max_bytes: u64,
        progress: Option<DownloadProgress>,
    ) -> Result<u64, HttpError> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|error| HttpError::Request {
                url: url.to_string(),
                message: error.to_string(),
            })?;
        if !response.status().is_success() {
            return Err(HttpError::Status {
                url: url.to_string(),
                status: response.status().as_u16(),
            });
        }
        let total = response.content_length().unwrap_or(0);
        if total > max_bytes {
            return Err(HttpError::TooLarge {
                url: url.to_string(),
            });
        }

        if let Some(parent) = destination.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| HttpError::Io {
                    path: parent.to_string_lossy().to_string(),
                    message: error.to_string(),
                })?;
        }
        let mut file = tokio::fs::File::create(destination)
            .await
            .map_err(|error| HttpError::Io {
                path: destination.to_string_lossy().to_string(),
                message: error.to_string(),
            })?;

        let mut written: u64 = 0;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| HttpError::Request {
                url: url.to_string(),
                message: error.to_string(),
            })?;
            written += chunk.len() as u64;
            if written > max_bytes {
                return Err(HttpError::TooLarge {
                    url: url.to_string(),
                });
            }
            file.write_all(&chunk)
                .await
                .map_err(|error| HttpError::Io {
                    path: destination.to_string_lossy().to_string(),
                    message: error.to_string(),
                })?;
            if let Some(callback) = &progress {
                callback(written, total);
            }
        }
        file.flush().await.map_err(|error| HttpError::Io {
            path: destination.to_string_lossy().to_string(),
            message: error.to_string(),
        })?;
        Ok(written)
    }
}
