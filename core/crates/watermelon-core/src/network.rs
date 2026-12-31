//! Network service.
//!
//! Owns the effective proxy and cookie selection. Collection is serialized:
//! two browser extractions at once would read the same profile database and
//! produce two identical jars, and an import racing a collection would leave
//! the vault and the metadata out of sync.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::{Mutex, RwLock};

use watermelon_domain::{
    AppSettings, CookieBrowser, CookieJar, CookieJarId, CookieJarSource, CookieMode,
    CookieSettings, NetworkSettings, ParsedCookieJar, ProxyEndpoint, ProxySettings,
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
    /// Serializes read-modify-write passes over the stored settings. The
    /// settings page and the cookie operations both change the same document,
    /// so they must not save a stale snapshot over each other.
    settings_write: Arc<Mutex<()>>,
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

/// Result of a cookie integrity pass.
pub struct CookieRepair {
    /// True when the stored list or the selection changed.
    pub changed: bool,
    /// Jar the settings should point at after the pass.
    pub selected: Option<CookieJarId>,
}

impl NetworkService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        settings_cache: Arc<RwLock<AppSettings>>,
        settings_store: Arc<dyn SettingsStore>,
        settings_write: Arc<Mutex<()>>,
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
            settings_write,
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
    ///
    /// A jar that vanished from the vault is not a failed download: the request
    /// simply continues without cookies. The switch and the selection stay as
    /// the user left them, and the warning in the log explains the fallback.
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
            self.logger.log(
                LogEntry::new(LogLevel::Warn, "network", "selected cookie jar is missing")
                    .field("jar_id", id.to_string()),
            );
            return Ok(None);
        };
        let file = self
            .files
            .materialize(&plaintext)
            .map_err(|error| error.to_string())?;
        Ok(Some(
            watermelon_engine_api::ResolvedCookies::new(file).with_jar(id),
        ))
    }

    /// Persists cookie rotation produced by an engine call.
    ///
    /// yt-dlp writes the updated jar back to the file it was given. Without
    /// this step a jar collected from a browser becomes stale after the first
    /// request, because YouTube rotates its session cookies on use. Cookies the
    /// engine did not touch are kept; for a key present in both files the fresh
    /// line wins, because it is the engine's current view after the request.
    pub async fn persist_materialized(
        &self,
        cookies: &watermelon_engine_api::ResolvedCookies,
    ) -> Result<bool, String> {
        let Some(id) = cookies.jar_id() else {
            return Ok(false);
        };
        let fresh = match tokio::fs::read_to_string(cookies.path()).await {
            Ok(value) => value,
            Err(_) => return Ok(false),
        };
        if fresh.trim().is_empty() {
            return Ok(false);
        }
        let parsed_fresh =
            ParsedCookieJar::parse_netscape(&fresh).map_err(|error| error.to_string())?;
        if parsed_fresh.is_empty() {
            return Ok(false);
        }

        let _guard = self.collection.lock().await;
        let Some(stored) = self
            .vault
            .read(id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(false);
        };
        let normalized = merge_netscape(&stored, "")?;
        let merged = merge_netscape(&stored, &fresh)?;
        if merged == normalized {
            return Ok(false);
        }
        let parsed = ParsedCookieJar::parse_netscape(&merged).map_err(|error| error.to_string())?;
        let Some(mut jar) = self
            .cookies
            .get(id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(false);
        };
        jar.domains = parsed.domains();
        jar.cookie_count = parsed.cookies.len() as u32;
        jar.expires_at = parsed.expires_at();
        self.vault
            .write(id, &merged)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .upsert(&jar)
            .await
            .map_err(|error| error.to_string())?;
        self.logger.log(
            LogEntry::new(LogLevel::Debug, "network", "cookie jar refreshed")
                .field("jar_id", id.to_string())
                .field("cookies", jar.cookie_count.to_string()),
        );
        Ok(true)
    }

    /// Applies a proxy block and returns the normalized settings.
    ///
    /// The `has_password` flag is derived from the vault, not from the client
    /// request, so the UI can never claim a password exists when it does not.
    /// Turning the proxy off keeps the stored password: the switch disables the
    /// route, it does not destroy a credential the user may need again.
    pub async fn apply_proxy(
        &self,
        mut proxy: ProxySettings,
        update: ProxyPasswordUpdate,
    ) -> Result<ProxySettings, String> {
        // A rejected configuration must not leave the vault half-applied, so
        // the previous secret is restored when validation fails.
        let previous = self
            .secrets
            .get(PROXY_PASSWORD_KEY)
            .await
            .map_err(|error| error.to_string())?;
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
        if matches!(&update, ProxyPasswordUpdate::Set(_)) {
            let has_username = proxy
                .endpoint
                .as_ref()
                .and_then(|endpoint| endpoint.username.as_ref())
                .is_some();
            if !has_username {
                match previous {
                    Some(value) => {
                        let _ = self.secrets.set(PROXY_PASSWORD_KEY, &value).await;
                    }
                    None => {
                        let _ = self.secrets.delete(PROXY_PASSWORD_KEY).await;
                    }
                }
                return Err("a password requires a username".to_string());
            }
        }
        if let Some(endpoint) = &mut proxy.endpoint {
            endpoint.has_password = stored && endpoint.username.is_some();
        }

        if let Err(error) = proxy.validate() {
            match previous {
                Some(value) => {
                    let _ = self.secrets.set(PROXY_PASSWORD_KEY, &value).await;
                }
                None => {
                    let _ = self.secrets.delete(PROXY_PASSWORD_KEY).await;
                }
            }
            return Err(error.to_string());
        }
        Ok(proxy)
    }

    /// Applies a cookie selection.
    ///
    /// A jar id that no longer exists falls back to the newest stored jar: the
    /// switch expresses the user's intent to use cookies, so a deleted file must
    /// not silently turn the next download into a cookie-less one. When no jar
    /// is left the selection is cleared and the switch stays on, which is the
    /// same state a user reaches by deleting the last jar.
    pub async fn apply_cookies(
        &self,
        mut cookies: CookieSettings,
    ) -> Result<CookieSettings, String> {
        if let Some(id) = cookies.jar_id {
            let selected = self
                .cookies
                .get(id)
                .await
                .map_err(|error| error.to_string())?
                .is_some()
                && self.usable(id).await;
            if !selected {
                let jars = self
                    .cookies
                    .list()
                    .await
                    .map_err(|error| error.to_string())?;
                let mut replacement = None;
                for jar in jars {
                    if self.usable(jar.id).await {
                        replacement = Some(jar.id);
                        break;
                    }
                }
                cookies.jar_id = replacement;
            }
        }
        cookies.validate().map_err(|error| error.to_string())?;
        Ok(cookies)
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
            let saved = self.settings().await.proxy.endpoint.clone();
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

    /// True when the encrypted contents of a jar can still be read.
    ///
    /// A row without a vault file is a leftover: it cannot be materialized for
    /// an engine call, so the interface must not offer it as usable.
    pub async fn usable(&self, id: CookieJarId) -> bool {
        self.vault
            .read(id)
            .await
            .map(|value| value.is_some())
            .unwrap_or(false)
    }

    /// Reads cookies from a browser profile, stores them and selects the jar.
    ///
    /// A second collection from the same browser and profile updates the
    /// existing jar instead of adding another one. The session is the same, so
    /// a new row would only multiply identical sources in the interface and
    /// leave older rows pointing at cookies the site already rotated.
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
        let source = CookieJarSource::Browser {
            browser,
            profile: profile.map(str::to_string),
        };
        let target = source.browser_target();
        let existing = self
            .cookies
            .list()
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|jar| jar.source.browser_target() == target)
            .map(|jar| jar.id);
        let jar = CookieJar {
            id: existing.unwrap_or_else(CookieJarId::new),
            source,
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

    /// Re-reads a browser jar in place.
    ///
    /// A site can rotate its session cookies at any moment. When a request is
    /// rejected for authentication, the newest browser state is the only
    /// source that can repair the jar without user input. The jar keeps its id,
    /// so the selection and every client reference stay valid.
    pub async fn refresh(
        &self,
        engine: &dyn Engine,
        engine_context: &EngineContext,
        id: CookieJarId,
    ) -> Result<bool, String> {
        let Some(jar) = self
            .cookies
            .get(id)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(false);
        };
        let Some((browser, profile)) = jar.source.browser_target() else {
            return Ok(false);
        };
        // The lock is taken before the extraction: two refreshes of one profile
        // would read the same database and the later write could replace a
        // newer session with an older one.
        let _guard = self.collection.lock().await;
        let plaintext = engine
            .extract_cookies(browser, profile.as_deref(), engine_context)
            .await
            .map_err(|error| error.info.message.clone())?;
        let parsed =
            ParsedCookieJar::parse_netscape(&plaintext).map_err(|error| error.to_string())?;
        if parsed.is_empty() {
            return Err("the browser profile returned no cookies".to_string());
        }
        let mut updated = jar;
        updated.domains = parsed.domains();
        updated.cookie_count = parsed.cookies.len() as u32;
        updated.collected_at = Utc::now();
        updated.expires_at = parsed.expires_at();
        self.vault
            .write(id, &plaintext)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .upsert(&updated)
            .await
            .map_err(|error| error.to_string())?;
        self.logger.log(
            LogEntry::new(
                LogLevel::Info,
                "network",
                "cookie jar refreshed from browser",
            )
            .field("jar_id", id.to_string())
            .field("cookies", updated.cookie_count.to_string()),
        );
        Ok(true)
    }

    /// Removes jars whose contents are gone and folds duplicate browser jars.
    ///
    /// The database can outlive the encrypted files, and older builds created a
    /// new jar for every collection. A row that cannot be materialized must not
    /// stay in the list, and one browser profile must have one jar. The newest
    /// jar wins because the list is ordered by collection time.
    pub async fn prune(&self) -> Result<CookieRepair, String> {
        let _guard = self.collection.lock().await;
        let _settings_guard = self.settings_write.lock().await;
        let settings = self
            .settings_store
            .load()
            .await
            .map_err(|error| error.to_string())?;
        let enabled = settings.network.cookies.mode == CookieMode::Jar;
        let mut selected = if enabled {
            settings.network.cookies.jar_id
        } else {
            None
        };
        let original = selected;
        let jars = self
            .cookies
            .list()
            .await
            .map_err(|error| error.to_string())?;
        let mut targets: HashSet<(CookieBrowser, Option<String>)> = HashSet::new();
        let mut kept: Vec<CookieJar> = Vec::new();
        let mut changed = false;
        for jar in jars {
            let usable = self.usable(jar.id).await;
            if !usable {
                self.remove_locked(jar.id).await?;
                if selected == Some(jar.id) {
                    selected = None;
                }
                changed = true;
                continue;
            }
            if let Some(target) = jar.source.browser_target() {
                if !targets.insert(target.clone()) {
                    self.remove_locked(jar.id).await?;
                    if selected == Some(jar.id) {
                        selected = kept
                            .iter()
                            .find(|other| other.source.browser_target().as_ref() == Some(&target))
                            .map(|other| other.id);
                    }
                    changed = true;
                    continue;
                }
            }
            kept.push(jar);
        }
        if enabled && selected.is_none() {
            selected = kept.first().map(|jar| jar.id);
        }
        if selected != original {
            let mut updated = settings;
            updated.network.cookies.jar_id = selected;
            self.settings_store
                .save(&updated)
                .await
                .map_err(|error| error.to_string())?;
            *self.settings_cache.write().await = updated;
            self.notify_changed();
            changed = true;
        }
        Ok(CookieRepair { changed, selected })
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

    /// Removes a jar from the vault and the database.
    ///
    /// Removing the selected jar selects the newest remaining one, because the
    /// switch expresses the user's intent to use cookies, not a single file.
    /// The mode is left untouched: only an explicit switch change disables it.
    pub async fn delete(&self, id: CookieJarId) -> Result<(), String> {
        let _guard = self.collection.lock().await;
        let _settings_guard = self.settings_write.lock().await;
        self.remove_locked(id).await?;
        let mut settings = self
            .settings_store
            .load()
            .await
            .map_err(|error| error.to_string())?;
        if settings.network.cookies.jar_id == Some(id) {
            let remaining = self
                .cookies
                .list()
                .await
                .map_err(|error| error.to_string())?;
            // A row without encrypted contents cannot be materialized. Selecting
            // it would make the next download fall back to no cookies without
            // saying why, so the first usable jar wins.
            let mut replacement = None;
            for jar in remaining {
                if self.usable(jar.id).await {
                    replacement = Some(jar.id);
                    break;
                }
            }
            settings.network.cookies.jar_id = replacement;
            self.settings_store
                .save(&settings)
                .await
                .map_err(|error| error.to_string())?;
            *self.settings_cache.write().await = settings;
            self.notify_changed();
        }
        Ok(())
    }

    /// Deletes a jar from the vault and the database. The caller holds the
    /// collection lock, so a rotation cannot write into a jar being removed.
    async fn remove_locked(&self, id: CookieJarId) -> Result<(), String> {
        self.vault
            .remove(id)
            .await
            .map_err(|error| error.to_string())?;
        self.cookies
            .delete(id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn select_jar(&self, id: CookieJarId) -> Result<(), String> {
        let _guard = self.settings_write.lock().await;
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

/// One raw Netscape line, kept only for the duration of a merge.
///
/// The domain parser deliberately drops cookie values, so metadata never
/// carries a secret. Persisting a rotation needs the raw lines, because a
/// rotated value must be written back exactly as the engine produced it.
struct RawCookieLine {
    key: (String, String, String),
    line: String,
}

/// Merges two Netscape cookie documents.
///
/// A key present in the fresh document always wins: the engine just wrote it
/// after the request and it carries the current value. Stored cookies absent
/// from the fresh document are kept, so a rotation never drops a cookie the
/// engine did not see. The header is always emitted, so a jar without one
/// compares equal to itself.
fn merge_netscape(stored: &str, fresh: &str) -> Result<String, String> {
    let mut merged: BTreeMap<(String, String, String), RawCookieLine> = BTreeMap::new();
    for cookie in parse_raw_cookies(stored)? {
        merged.insert(cookie.key.clone(), cookie);
    }
    for cookie in parse_raw_cookies(fresh)? {
        merged.insert(cookie.key.clone(), cookie);
    }
    let mut output = String::from("# Netscape HTTP Cookie File\n");
    for cookie in merged.values() {
        output.push_str(&cookie.line);
        output.push('\n');
    }
    Ok(output)
}

fn parse_raw_cookies(raw: &str) -> Result<Vec<RawCookieLine>, String> {
    let mut cookies = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let (http_only, body) = match line.strip_prefix("#HttpOnly_") {
            Some(rest) => (true, rest),
            None => {
                if line.starts_with('#') {
                    continue;
                }
                (false, line)
            }
        };
        let fields: Vec<&str> = body.split('\t').collect();
        if fields.len() < 7 {
            return Err(format!(
                "line {}: expected seven tab separated fields",
                index + 1
            ));
        }
        let domain = fields[0]
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        let path = fields[2].trim().to_string();
        let name = fields[5].trim().to_string();
        if domain.is_empty() || path.is_empty() || name.is_empty() {
            return Err(format!("line {}: empty cookie field", index + 1));
        }
        fields[4]
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("line {}: invalid expiry", index + 1))?;
        let line = if http_only {
            format!("#HttpOnly_{body}")
        } else {
            body.to_string()
        };
        cookies.push(RawCookieLine {
            key: (domain, path, name),
            line,
        });
    }
    Ok(cookies)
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
