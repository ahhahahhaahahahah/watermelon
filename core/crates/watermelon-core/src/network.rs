//! Network service.
//!
//! Owns the effective proxy and cookie selection. Collection is serialized:
//! two browser extractions at once would read the same profile database and
//! produce two identical jars, and an import racing a collection would leave
//! the vault and the metadata out of sync.

use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::{Mutex, RwLock};

use watermelon_domain::{
    AppSettings, CookieBrowser, CookieJar, CookieJarId, CookieJarSource, CookieMode,
    NetworkSettings, ParsedCookieJar, ProxyEndpoint, ProxyMode,
};
use watermelon_engine_api::{Engine, EngineContext};
use watermelon_infrastructure::NetworkState;
use watermelon_ports::{
    CookieFileGuard, CookieStore, CookieVault, FileSystem, LogEntry, LogLevel, Logger, ProxyTest,
    ProxyTester, SecretStore, SettingsStore,
};

use crate::context::CoreContext;

/// Key under which the proxy password is stored in the operating system vault.
pub const PROXY_PASSWORD_KEY: &str = "network.proxy.password";

const MAX_COOKIE_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// What to do with the stored proxy password during a settings update.
#[derive(Debug, Clone)]
pub enum ProxyPasswordUpdate {
    Unchanged,
    Set(String),
    Clear,
}

pub struct NetworkService {
    settings_cache: Arc<RwLock<AppSettings>>,
    settings_store: Arc<dyn SettingsStore>,
    secrets: Arc<dyn SecretStore>,
    vault: Arc<dyn CookieVault>,
    cookies: Arc<dyn CookieStore>,
    files: Arc<dyn CookieFileGuard>,
    tester: Arc<dyn ProxyTester>,
    logger: Arc<dyn Logger>,
    /// Shared with the HTTP client. Bumping it invalidates the cached client
    /// so a saved proxy applies without restarting the core.
    network_state: Arc<NetworkState>,
    collection: Mutex<()>,
}

impl NetworkService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings_cache: Arc<RwLock<AppSettings>>,
        settings_store: Arc<dyn SettingsStore>,
        secrets: Arc<dyn SecretStore>,
        vault: Arc<dyn CookieVault>,
        cookies: Arc<dyn CookieStore>,
        files: Arc<dyn CookieFileGuard>,
        tester: Arc<dyn ProxyTester>,
        logger: Arc<dyn Logger>,
        network_state: Arc<NetworkState>,
    ) -> Self {
        Self {
            settings_cache,
            settings_store,
            secrets,
            vault,
            cookies,
            files,
            tester,
            logger,
            network_state,
            collection: Mutex::new(()),
        }
    }

    /// Marks the effective network configuration as changed.
    pub fn notify_changed(&self) {
        self.network_state.bump();
    }

    pub async fn settings(&self) -> NetworkSettings {
        self.settings_cache.read().await.network.clone()
    }

    /// Resolves the proxy for an engine call. The password is read from the
    /// vault only when the endpoint declares one, so a proxy without
    /// authentication never touches the credential store.
    pub async fn resolve(&self) -> Result<watermelon_engine_api::ResolvedNetwork, String> {
        let network = self.settings().await;
        let proxy = match network.proxy.active() {
            Some(endpoint) => {
                let password = if endpoint.has_password {
                    self.secrets
                        .get(PROXY_PASSWORD_KEY)
                        .await
                        .map_err(|error| error.to_string())?
                } else {
                    None
                };
                Some(watermelon_engine_api::ResolvedProxy {
                    url: endpoint.url(),
                    username: endpoint.username.clone(),
                    password,
                })
            }
            None => None,
        };
        Ok(watermelon_engine_api::ResolvedNetwork {
            proxy,
            bypass: network.proxy.bypass.clone(),
            impersonate: network.impersonate.clone(),
        })
    }

    /// Materializes the selected cookie jar into a private file for one engine
    /// call. The file disappears when the returned value is dropped.
    pub async fn materialize(
        &self,
    ) -> Result<Option<watermelon_engine_api::ResolvedCookies>, String> {
        let network = self.settings().await;
        if network.cookies.mode != CookieMode::Jar {
            return Ok(None);
        }
        let Some(id) = network.cookies.jar_id else {
            return Ok(None);
        };
        let Some(plaintext) = self
            .vault
            .read(id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Err("the selected cookie jar is missing from the vault".to_string());
        };
        let file = self
            .files
            .materialize(&plaintext)
            .map_err(|error| error.to_string())?;
        Ok(Some(watermelon_engine_api::ResolvedCookies::new(file)))
    }

    /// Applies a settings update and returns the normalized network settings.
    ///
    /// The `has_password` flag is derived from the vault, not from the client
    /// request, so the UI can never claim a password exists when it does not.
    pub async fn apply(
        &self,
        mut network: NetworkSettings,
        update: ProxyPasswordUpdate,
    ) -> Result<NetworkSettings, String> {
        match &update {
            ProxyPasswordUpdate::Unchanged => {}
            ProxyPasswordUpdate::Set(value) => {
                self.secrets
                    .set(PROXY_PASSWORD_KEY, value)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            ProxyPasswordUpdate::Clear => {
                self.secrets
                    .delete(PROXY_PASSWORD_KEY)
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }

        let stored = self
            .secrets
            .get(PROXY_PASSWORD_KEY)
            .await
            .map_err(|error| error.to_string())?
            .is_some();
        let password_present = match update {
            ProxyPasswordUpdate::Set(_) => true,
            ProxyPasswordUpdate::Clear => false,
            ProxyPasswordUpdate::Unchanged => stored,
        };

        if network.proxy.mode == ProxyMode::Disabled {
            if stored {
                self.secrets
                    .delete(PROXY_PASSWORD_KEY)
                    .await
                    .map_err(|error| error.to_string())?;
            }
            if let Some(endpoint) = &mut network.proxy.endpoint {
                endpoint.has_password = false;
            }
        } else if let Some(endpoint) = &mut network.proxy.endpoint {
            endpoint.has_password = password_present && endpoint.username.is_some();
        }

        network.validate().map_err(|error| error.to_string())?;
        Ok(network)
    }

    /// Tests a proxy, or a direct connection when no endpoint is given.
    ///
    /// When the tested endpoint is the saved one and no password is supplied,
    /// the stored password is used. This lets a headless client verify the
    /// configured proxy without ever reading the secret itself.
    pub async fn test(
        &self,
        endpoint: Option<&ProxyEndpoint>,
        password: Option<&str>,
    ) -> ProxyTest {
        let stored = if password.is_none() {
            let saved = self.settings().await.proxy.active().cloned();
            let matches_saved = match (endpoint, saved.as_ref()) {
                (Some(test), Some(saved)) => test.same_target(saved),
                _ => false,
            };
            if matches_saved {
                self.secrets.get(PROXY_PASSWORD_KEY).await.ok().flatten()
            } else {
                None
            }
        } else {
            None
        };
        let password = password.or(stored.as_deref());
        self.tester.test(endpoint, password).await
    }

    pub async fn list(&self) -> Result<Vec<CookieJar>, String> {
        self.cookies.list().await.map_err(|error| error.to_string())
    }

    /// Reads cookies from a browser profile, stores them and selects the jar.
    pub async fn collect(
        &self,
        engine: &dyn Engine,
        engine_context: &EngineContext,
        browser: CookieBrowser,
        profile: Option<&str>,
    ) -> Result<CookieJar, String> {
        let _guard = self.collection.lock().await;
        let plaintext = engine
            .extract_cookies(browser, profile, engine_context)
            .await
            .map_err(|error| error.info.message.clone())?;
        let parsed =
            ParsedCookieJar::parse_netscape(&plaintext).map_err(|error| error.to_string())?;
        if parsed.is_empty() {
            return Err("the browser profile returned no cookies".to_string());
        }
        let jar = CookieJar {
            id: CookieJarId::new(),
            source: CookieJarSource::Browser {
                browser,
                profile: profile.map(str::to_string),
            },
            domains: parsed.domains(),
            cookie_count: parsed.cookies.len() as u32,
            collected_at: Utc::now(),
            expires_at: parsed.expires_at(),
        };
        self.vault
            .write(jar.id, &plaintext)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .upsert(&jar)
            .await
            .map_err(|error| error.to_string())?;
        self.select_jar(jar.id).await?;
        self.logger.log(
            LogEntry::new(LogLevel::Info, "network", "cookie jar collected")
                .field("jar_id", jar.id.to_string())
                .field("domains", jar.domains.len().to_string())
                .field("cookies", jar.cookie_count.to_string()),
        );
        Ok(jar)
    }

    /// Imports a Netscape cookie file supplied by the user.
    pub async fn import(&self, fs: &Arc<dyn FileSystem>, path: &str) -> Result<CookieJar, String> {
        let _guard = self.collection.lock().await;
        let bytes = fs
            .read_bytes(Path::new(path), MAX_COOKIE_FILE_BYTES)
            .await
            .map_err(|error| error.to_string())?;
        let plaintext = String::from_utf8(bytes)
            .map_err(|_| "the cookie file is not valid UTF-8".to_string())?;
        let parsed =
            ParsedCookieJar::parse_netscape(&plaintext).map_err(|error| error.to_string())?;
        if parsed.is_empty() {
            return Err("the cookie file contains no cookies".to_string());
        }
        let jar = CookieJar {
            id: CookieJarId::new(),
            source: CookieJarSource::Import,
            domains: parsed.domains(),
            cookie_count: parsed.cookies.len() as u32,
            collected_at: Utc::now(),
            expires_at: parsed.expires_at(),
        };
        self.vault
            .write(jar.id, &plaintext)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .upsert(&jar)
            .await
            .map_err(|error| error.to_string())?;
        self.select_jar(jar.id).await?;
        self.logger.log(
            LogEntry::new(LogLevel::Info, "network", "cookie jar imported")
                .field("jar_id", jar.id.to_string())
                .field("cookies", jar.cookie_count.to_string()),
        );
        Ok(jar)
    }

    /// Removes a jar from the vault and the database. If it was selected, the
    /// selection is cleared so the next download does not reference a missing
    /// secret.
    pub async fn delete(&self, id: CookieJarId) -> Result<(), String> {
        let _guard = self.collection.lock().await;
        self.vault
            .remove(id)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .delete(id)
            .await
            .map_err(|error| error.to_string())?;
        let mut settings = self
            .settings_store
            .load()
            .await
            .map_err(|error| error.to_string())?;
        if settings.network.cookies.jar_id == Some(id) {
            settings.network.clear_cookie_jar();
            self.settings_store
                .save(&settings)
                .await
                .map_err(|error| error.to_string())?;
            *self.settings_cache.write().await = settings;
            self.notify_changed();
        }
        Ok(())
    }

    async fn select_jar(&self, id: CookieJarId) -> Result<(), String> {
        let mut settings = self
            .settings_store
            .load()
            .await
            .map_err(|error| error.to_string())?;
        settings.network.cookies.mode = CookieMode::Jar;
        settings.network.cookies.jar_id = Some(id);
        self.settings_store
            .save(&settings)
            .await
            .map_err(|error| error.to_string())?;
        *self.settings_cache.write().await = settings;
        self.notify_changed();
        Ok(())
    }
}

/// Returns the active jar id from the settings snapshot.
pub async fn active_jar_id(context: &CoreContext) -> Option<CookieJarId> {
    let network = context.network.settings().await;
    if network.cookies.mode == CookieMode::Jar {
        network.cookies.jar_id
    } else {
        None
    }
}
