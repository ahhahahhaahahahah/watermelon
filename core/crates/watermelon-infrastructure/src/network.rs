//! Network state shared by the HTTP client and the core services.
//!
//! The settings cache is the single source of truth for proxy and cookie
//! selection. The generation counter lets the HTTP client rebuild a cached
//! reqwest client only when the proxy configuration actually changed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;

use watermelon_domain::{AppSettings, CookieJarId, NetworkSettings};
use watermelon_ports::{CookieVault, NetworkConfigSource, SecretError, SecretStore};

/// Key under which the proxy password is stored in the operating system vault.
pub const PROXY_PASSWORD_KEY: &str = "network.proxy.password";

pub struct NetworkState {
    settings: Arc<RwLock<AppSettings>>,
    secrets: Arc<dyn SecretStore>,
    vault: Arc<dyn CookieVault>,
    generation: AtomicU64,
}

impl NetworkState {
    pub fn new(
        settings: Arc<RwLock<AppSettings>>,
        secrets: Arc<dyn SecretStore>,
        vault: Arc<dyn CookieVault>,
    ) -> Self {
        Self {
            settings,
            secrets,
            vault,
            generation: AtomicU64::new(1),
        }
    }

    /// Marks the configuration as changed and returns the new generation.
    pub fn bump(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }
}

#[async_trait]
impl NetworkConfigSource for NetworkState {
    async fn network_settings(&self) -> NetworkSettings {
        self.settings.read().await.network.clone()
    }

    fn network_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    async fn proxy_password(&self) -> Result<Option<String>, SecretError> {
        self.secrets.get(PROXY_PASSWORD_KEY).await
    }

    async fn read_cookie_jar(&self, id: CookieJarId) -> Result<Option<String>, SecretError> {
        self.vault.read(id).await
    }
}
