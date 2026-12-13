//! Engine execution context.
//!
//! Engines receive resolved tool paths, the capability set, a process runner,
//! the resolved network configuration and a cancellation token. They never
//! search PATH on their own and never read environment variables to discover
//! tools or credentials.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use watermelon_domain::{CapabilitySet, CookieJarId};
use watermelon_ports::{CookieFile, FileSystem, ProcessRunner};

/// Environment variables that carry proxy configuration.
///
/// Both cases are listed because Windows is case-insensitive for the
/// environment while the tools reading it are not, and Python checks the lower
/// case names. Every key is removed before a child starts, so a proxy set for
/// the parent shell cannot silently affect a download.
pub const PROXY_ENV_KEYS: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
];

#[derive(Clone)]
pub struct ResolvedProxy {
    /// `scheme://host:port`, without credentials.
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl std::fmt::Debug for ResolvedProxy {
    /// Never prints the password. The structure reaches logs and diagnostics,
    /// so only the fact that a secret exists is visible.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResolvedProxy")
            .field("url", &self.url)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl ResolvedProxy {
    pub fn is_socks(&self) -> bool {
        self.url.starts_with("socks5://") || self.url.starts_with("socks5h://")
    }

    /// URL with credentials, for environment based proxy configuration.
    pub fn authenticated_url(&self) -> String {
        let Some(username) = &self.username else {
            return self.url.clone();
        };
        let scheme_end = self.url.find("://").map(|index| index + 3).unwrap_or(0);
        let credentials = match &self.password {
            Some(password) => format!(
                "{}:{}",
                encode_userinfo(username),
                encode_userinfo(password)
            ),
            None => encode_userinfo(username),
        };
        format!(
            "{}{}@{}",
            &self.url[..scheme_end],
            credentials,
            &self.url[scheme_end..]
        )
    }
}

/// Resolved network configuration for one engine call.
#[derive(Debug, Clone, Default)]
pub struct ResolvedNetwork {
    pub proxy: Option<ResolvedProxy>,
    pub bypass: Vec<String>,
    pub impersonate: Option<String>,
}

impl ResolvedNetwork {
    /// Environment overrides for a child process.
    ///
    /// Every proxy variable is removed first. A SOCKS proxy is exported through
    /// `ALL_PROXY` only, because HTTP proxy variables would route HTTP traffic
    /// through a SOCKS endpoint and fail before the SOCKS handler is reached.
    pub fn proxy_environment(&self) -> Vec<(String, Option<String>)> {
        let mut environment: Vec<(String, Option<String>)> = PROXY_ENV_KEYS
            .iter()
            .map(|key| ((*key).to_string(), None))
            .collect();
        let Some(proxy) = &self.proxy else {
            return environment;
        };
        let value = proxy.authenticated_url();
        let keys: &[&str] = if proxy.is_socks() {
            &["ALL_PROXY", "all_proxy"]
        } else {
            &["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]
        };
        for key in keys {
            environment.push(((*key).to_string(), Some(value.clone())));
        }
        if !self.bypass.is_empty() {
            let bypass = self.bypass.join(",");
            environment.push(("NO_PROXY".to_string(), Some(bypass.clone())));
            environment.push(("no_proxy".to_string(), Some(bypass)));
        }
        environment
    }
}

/// Cookie file materialized for one engine call.
///
/// The file is deleted when the last clone of this value is dropped, which
/// happens after the engine process exits. The jar id travels with the file so
/// a rotation is written back to the jar it came from even if the user selects
/// another jar while the engine is running.
#[derive(Clone)]
pub struct ResolvedCookies {
    file: Arc<CookieFile>,
    jar_id: Option<CookieJarId>,
}

impl ResolvedCookies {
    pub fn new(file: CookieFile) -> Self {
        Self {
            file: Arc::new(file),
            jar_id: None,
        }
    }

    pub fn with_jar(mut self, jar_id: CookieJarId) -> Self {
        self.jar_id = Some(jar_id);
        self
    }

    pub fn jar_id(&self) -> Option<CookieJarId> {
        self.jar_id
    }

    pub fn path(&self) -> &Path {
        self.file.path()
    }
}

#[derive(Debug, Clone)]
pub struct ToolchainPaths {
    pub set_id: String,
    pub python: PathBuf,
    pub venv_python: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub ffmpeg_dir: PathBuf,
    pub deno: Option<PathBuf>,
    pub aria2c: Option<PathBuf>,
    /// Directories that must be prepended to PATH for the child process.
    pub bin_dirs: Vec<PathBuf>,
}

impl ToolchainPaths {
    /// Builds a PATH value that starts with the managed directories and keeps
    /// the system PATH so Windows can still resolve its own DLLs.
    pub fn path_value(&self) -> String {
        let mut parts: Vec<String> = self
            .bin_dirs
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        if let Ok(system) = std::env::var("PATH") {
            parts.push(system);
        }
        parts.join(";")
    }
}

#[derive(Clone)]
pub struct EngineContext {
    pub paths: ToolchainPaths,
    pub capabilities: CapabilitySet,
    pub process: Arc<dyn ProcessRunner>,
    pub fs: Arc<dyn FileSystem>,
    pub cancel: CancellationToken,
    pub data_dir: PathBuf,
    pub network: ResolvedNetwork,
    pub cookies: Option<ResolvedCookies>,
}

/// Percent-encodes a proxy credential for the user information section.
fn encode_userinfo(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let allowed = byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~');
        if allowed {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}
