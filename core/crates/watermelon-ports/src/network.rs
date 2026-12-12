//! Network configuration and cookie materialization ports.
//!
//! The core resolves the effective proxy and cookie jar once per engine call.
//! Credentials never travel with a settings snapshot or a job: they are read
//! from the operating system vault at the moment a process is started.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use watermelon_domain::{CookieJarId, NetworkSettings, ProxyEndpoint};

use crate::secrets::SecretError;

#[async_trait]
pub trait NetworkConfigSource: Send + Sync {
    /// Current network settings, served from memory.
    async fn network_settings(&self) -> NetworkSettings;

    /// Monotonic counter that changes when the proxy configuration changes.
    /// The HTTP client uses it to decide when a cached client is stale.
    fn network_generation(&self) -> u64;

    /// Proxy password from the vault. `None` when no proxy password is stored.
    async fn proxy_password(&self) -> Result<Option<String>, SecretError>;

    /// Encrypted cookie jar contents, decrypted on demand.
    async fn read_cookie_jar(&self, id: CookieJarId) -> Result<Option<String>, SecretError>;
}

#[async_trait]
pub trait CookieVault: Send + Sync {
    async fn write(&self, id: CookieJarId, plaintext: &str) -> Result<(), SecretError>;
    async fn read(&self, id: CookieJarId) -> Result<Option<String>, SecretError>;
    async fn remove(&self, id: CookieJarId) -> Result<(), SecretError>;
}

/// Keeps a materialized cookie file alive.
///
/// The platform implementation holds an operating system handle whose closure
/// deletes the file, so a crash cannot leave plaintext cookies on disk.
pub trait CookieFileLease: Send + Sync {}

/// A private cookie file that exists only while the value is alive.
pub struct CookieFile {
    path: PathBuf,
    _lease: Arc<dyn CookieFileLease>,
}

impl CookieFile {
    pub fn new(path: PathBuf, lease: Arc<dyn CookieFileLease>) -> Self {
        Self {
            path,
            _lease: lease,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub trait CookieFileGuard: Send + Sync {
    /// Writes plaintext cookies into a private temporary file. The file is
    /// removed by the operating system when the returned value is dropped.
    fn materialize(&self, plaintext: &str) -> Result<CookieFile, SecretError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyTest {
    pub ok: bool,
    pub latency_ms: u64,
    pub status: Option<u16>,
    pub error: Option<String>,
}

#[async_trait]
pub trait ProxyTester: Send + Sync {
    /// Performs a small request through the given proxy. `None` tests a direct
    /// connection, which proves the test itself works before a proxy is saved.
    async fn test(&self, proxy: Option<&ProxyEndpoint>, password: Option<&str>) -> ProxyTest;
}
