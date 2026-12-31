//! HTTP client implementation.
//!
//! Every response has a hard size limit. Downloads stream to disk and never
//! buffer a whole artifact in memory. The client is rebuilt when the network
//! generation changes, so a proxy saved in Settings applies to toolchain
//! downloads and update checks without restarting the core.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock;

use watermelon_domain::{NetworkSettings, ProxyEndpoint, ProxyMode, ProxySettings};
use watermelon_ports::{
    DownloadProgress, HttpClient, HttpError, NetworkConfigSource, ProxyTest, ProxyTester,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);
const TEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Reachability probe for the proxy test.
///
/// The endpoint answers `204 No Content`, so a successful test transfers no
/// payload and does not depend on any project infrastructure.
const PROXY_TEST_URL: &str = "https://www.gstatic.com/generate_204";

struct CachedClient {
    generation: u64,
    client: reqwest::Client,
}

pub struct ReqwestHttpClient {
    network: Arc<dyn NetworkConfigSource>,
    cache: RwLock<Option<CachedClient>>,
}

impl ReqwestHttpClient {
    pub fn new(network: Arc<dyn NetworkConfigSource>) -> Result<Self, HttpError> {
        Ok(Self {
            network,
            cache: RwLock::new(None),
        })
    }

    /// Returns a client that matches the current network generation.
    async fn client(&self) -> Result<reqwest::Client, HttpError> {
        let generation = self.network.network_generation();
        if let Some(cached) = self.cache.read().await.as_ref() {
            if cached.generation == generation {
                return Ok(cached.client.clone());
            }
        }

        let mut cache = self.cache.write().await;
        if let Some(cached) = cache.as_ref() {
            if cached.generation == generation {
                return Ok(cached.client.clone());
            }
        }

        let settings = self.network.network_settings().await;
        let password = if settings
            .proxy
            .active()
            .map(|endpoint| endpoint.has_password)
            .unwrap_or(false)
        {
            self.network
                .proxy_password()
                .await
                .map_err(|error| HttpError::Request {
                    url: "proxy".to_string(),
                    message: error.to_string(),
                })?
        } else {
            None
        };
        let client = build_client(&settings, password.as_deref(), REQUEST_TIMEOUT)?;
        *cache = Some(CachedClient {
            generation,
            client: client.clone(),
        });
        Ok(client)
    }

    async fn read_limited(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, HttpError> {
        let client = self.client().await?;
        let response = client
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

/// Builds a client for the given settings.
///
/// The proxy is applied to every scheme reqwest supports, including SOCKS5.
/// Bypass entries are host suffixes, matching the convention used by browsers
/// and by `NO_PROXY`.
fn build_client(
    settings: &NetworkSettings,
    password: Option<&str>,
    timeout: Duration,
) -> Result<reqwest::Client, HttpError> {
    let mut builder = reqwest::Client::builder()
        .user_agent(concat!("Watermelon/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout);

    if let Some(endpoint) = settings.proxy.active() {
        let mut proxy =
            reqwest::Proxy::all(endpoint.url()).map_err(|error| HttpError::Request {
                url: "proxy".to_string(),
                message: error.to_string(),
            })?;
        if let Some(username) = &endpoint.username {
            proxy = proxy.basic_auth(username, password.unwrap_or(""));
        }
        // Bypass entries belong to the proxy, not to the builder: in this
        // reqwest version `ClientBuilder::no_proxy` only disables proxy use.
        let bypass = settings.proxy.bypass.join(",");
        proxy = proxy.no_proxy(reqwest::NoProxy::from_string(&bypass));
        builder = builder.proxy(proxy);
    } else {
        // A disabled proxy must mean a direct connection, not whatever system
        // proxy the environment may configure.
        builder = builder.no_proxy();
    }

    builder.build().map_err(|error| HttpError::Request {
        url: "client".to_string(),
        message: error.to_string(),
    })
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

    async fn final_url(&self, url: &str) -> Result<String, HttpError> {
        let client = self.client().await?;
        let response = client
            .head(url)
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
        Ok(response.url().to_string())
    }

    async fn download_to_file(
        &self,
        url: &str,
        destination: &Path,
        max_bytes: u64,
        progress: Option<DownloadProgress>,
    ) -> Result<u64, HttpError> {
        let client = self.client().await?;
        let response = client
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

        let mut partial = destination.as_os_str().to_os_string();
        partial.push(".part");
        let partial = std::path::PathBuf::from(partial);
        if let Some(parent) = partial.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| HttpError::Io {
                    path: parent.to_string_lossy().to_string(),
                    message: error.to_string(),
                })?;
        }
        let mut file = tokio::fs::File::create(&partial)
            .await
            .map_err(|error| HttpError::Io {
                path: partial.to_string_lossy().to_string(),
                message: error.to_string(),
            })?;

        let outcome: Result<u64, HttpError> = async {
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
                        path: partial.to_string_lossy().to_string(),
                        message: error.to_string(),
                    })?;
                if let Some(callback) = &progress {
                    callback(written, total);
                }
            }
            Ok(written)
        }
        .await;

        let written = match outcome {
            Ok(written) => written,
            Err(error) => {
                drop(file);
                let _ = tokio::fs::remove_file(&partial).await;
                return Err(error);
            }
        };
        if let Err(error) = file.flush().await {
            drop(file);
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(HttpError::Io {
                path: partial.to_string_lossy().to_string(),
                message: error.to_string(),
            });
        }
        drop(file);
        if let Err(error) = tokio::fs::rename(&partial, destination).await {
            let _ = tokio::fs::remove_file(&partial).await;
            return Err(HttpError::Io {
                path: destination.to_string_lossy().to_string(),
                message: error.to_string(),
            });
        }
        Ok(written)
    }
}

#[async_trait]
impl ProxyTester for ReqwestHttpClient {
    async fn test(&self, proxy: Option<&ProxyEndpoint>, password: Option<&str>) -> ProxyTest {
        let settings = NetworkSettings {
            proxy: ProxySettings {
                mode: if proxy.is_some() {
                    ProxyMode::Manual
                } else {
                    ProxyMode::Disabled
                },
                endpoint: proxy.cloned(),
                bypass: Vec::new(),
            },
            ..NetworkSettings::default()
        };
        let client = match build_client(&settings, password, TEST_TIMEOUT) {
            Ok(client) => client,
            Err(error) => {
                return ProxyTest {
                    ok: false,
                    latency_ms: 0,
                    status: None,
                    error: Some(error.to_string()),
                }
            }
        };
        let started = Instant::now();
        match client.get(PROXY_TEST_URL).send().await {
            Ok(response) => ProxyTest {
                ok: response.status().is_success(),
                latency_ms: started.elapsed().as_millis() as u64,
                status: Some(response.status().as_u16()),
                error: None,
            },
            Err(error) => ProxyTest {
                ok: false,
                latency_ms: started.elapsed().as_millis() as u64,
                status: None,
                error: Some(error.to_string()),
            },
        }
    }
}
