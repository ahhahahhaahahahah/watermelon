//! Network configuration.
//!
//! Proxy credentials and cookie contents are secrets. They live in the
//! operating system vault, never in settings or in a job snapshot. This module
//! holds the typed configuration, its validation rules and the display forms
//! that are safe to log.

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::CookieJarId;

const MAX_BYPASS_ENTRIES: usize = 64;
const MAX_BYPASS_LEN: usize = 255;
const MAX_IMPERSONATE_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    Disabled,
    Manual,
}

impl ProxyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Manual => "manual",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "disabled" => Self::Disabled,
            "manual" => Self::Manual,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyScheme {
    Http,
    Https,
    Socks5,
    Socks5h,
}

impl ProxyScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
            Self::Socks5h => "socks5h",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "http" => Self::Http,
            "https" => Self::Https,
            "socks5" => Self::Socks5,
            "socks5h" => Self::Socks5h,
            _ => return None,
        })
    }

    /// True when the proxy resolves host names remotely. Both SOCKS variants
    /// are supported by yt-dlp through PySocks; the difference matters for DNS
    /// leaks, so the scheme is preserved exactly as the user selected it.
    pub fn is_socks(self) -> bool {
        matches!(self, Self::Socks5 | Self::Socks5h)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyEndpoint {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    /// True when a password is stored in the vault. The password itself never
    /// travels with the settings snapshot.
    #[serde(default)]
    pub has_password: bool,
}

impl ProxyEndpoint {
    pub fn validate(&self) -> Result<(), DomainError> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(invalid("network.proxy.host", "host must not be empty"));
        }
        if host.len() > 255 {
            return Err(invalid("network.proxy.host", "host is too long"));
        }
        if host.contains('/') || host.contains('@') || host.contains(char::is_whitespace) {
            return Err(invalid(
                "network.proxy.host",
                "host must be a bare host name or address",
            ));
        }
        if host.starts_with('[') != host.ends_with(']') {
            return Err(invalid(
                "network.proxy.host",
                "an IPv6 literal must be wrapped in brackets",
            ));
        }
        if !host.starts_with('[')
            && !host.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_')
            })
        {
            return Err(invalid(
                "network.proxy.host",
                "host contains unsupported characters",
            ));
        }
        if self.port == 0 {
            return Err(invalid("network.proxy.port", "port must not be zero"));
        }
        if let Some(username) = &self.username {
            if username.trim().is_empty() {
                return Err(invalid(
                    "network.proxy.username",
                    "username must not be empty",
                ));
            }
            if username.contains(':') || username.contains('@') {
                return Err(invalid(
                    "network.proxy.username",
                    "username must not contain ':' or '@'",
                ));
            }
            if self.has_password && username.is_empty() {
                return Err(invalid(
                    "network.proxy.password",
                    "a password requires a username",
                ));
            }
        } else if self.has_password {
            return Err(invalid(
                "network.proxy.password",
                "a password requires a username",
            ));
        }
        Ok(())
    }

    /// `scheme://host:port` without credentials.
    pub fn url(&self) -> String {
        format!("{}://{}:{}", self.scheme.as_str(), self.host, self.port)
    }

    /// Display form used in logs and diagnostics.
    pub fn display(&self) -> String {
        self.url()
    }

    /// True when two endpoints address the same proxy and user.
    ///
    /// The stored password flag is intentionally ignored: a caller testing the
    /// saved proxy does not resend the password, so the comparison must still
    /// recognize the endpoint and let the vault supply the secret.
    pub fn same_target(&self, other: &Self) -> bool {
        self.scheme == other.scheme
            && self.host.eq_ignore_ascii_case(&other.host)
            && self.port == other.port
            && self.username == other.username
    }

    /// Parses `scheme://[user[:password]@]host:port`.
    ///
    /// The password is returned separately so the caller can put it in the
    /// vault instead of keeping it in the endpoint. Used by the command line
    /// client, where a full proxy URL is the natural input.
    pub fn from_url(value: &str) -> Option<(Self, Option<String>)> {
        let parsed = url::Url::parse(value.trim()).ok()?;
        let scheme = ProxyScheme::parse(parsed.scheme())?;
        let host = parsed.host_str()?;
        if host.is_empty() {
            return None;
        }
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let port = parsed.port().unwrap_or(match scheme {
            ProxyScheme::Http => 8080,
            ProxyScheme::Https => 443,
            ProxyScheme::Socks5 | ProxyScheme::Socks5h => 1080,
        });
        let username = if parsed.username().is_empty() {
            None
        } else {
            Some(decode_userinfo(parsed.username()))
        };
        let password = parsed.password().map(decode_userinfo);
        Some((
            Self {
                scheme,
                host,
                port,
                username,
                has_password: password.is_some(),
            },
            password,
        ))
    }
}

/// Decodes percent escapes in a user information field.
fn decode_userinfo(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| value.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub mode: ProxyMode,
    pub endpoint: Option<ProxyEndpoint>,
    pub bypass: Vec<String>,
}

impl ProxySettings {
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.bypass.len() > MAX_BYPASS_ENTRIES {
            return Err(invalid("network.proxy.bypass", "too many bypass entries"));
        }
        for entry in &self.bypass {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                return Err(invalid(
                    "network.proxy.bypass",
                    "bypass entries must not be empty",
                ));
            }
            if trimmed.len() > MAX_BYPASS_LEN
                || trimmed.contains(char::is_whitespace)
                || trimmed.contains('/')
            {
                return Err(invalid(
                    "network.proxy.bypass",
                    "a bypass entry must be a bare host suffix",
                ));
            }
        }
        match self.mode {
            ProxyMode::Disabled => Ok(()),
            ProxyMode::Manual => {
                let endpoint = self
                    .endpoint
                    .as_ref()
                    .ok_or_else(|| invalid("network.proxy", "manual mode requires an endpoint"))?;
                endpoint.validate()
            }
        }
    }

    pub fn active(&self) -> Option<&ProxyEndpoint> {
        match self.mode {
            ProxyMode::Disabled => None,
            ProxyMode::Manual => self.endpoint.as_ref(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CookieMode {
    #[default]
    Disabled,
    Jar,
}

impl CookieMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Jar => "jar",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "disabled" => Self::Disabled,
            "jar" => Self::Jar,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CookieSettings {
    pub mode: CookieMode,
    pub jar_id: Option<CookieJarId>,
}

impl CookieSettings {
    pub fn validate(&self) -> Result<(), DomainError> {
        match self.mode {
            CookieMode::Disabled => Ok(()),
            CookieMode::Jar => {
                if self.jar_id.is_none() {
                    return Err(invalid(
                        "network.cookies",
                        "cookie mode requires a selected jar",
                    ));
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub proxy: ProxySettings,
    pub cookies: CookieSettings,
    /// Browser impersonation target understood by the engine, for example
    /// `chrome`. Kept as an explicit setting because it changes which TLS
    /// fingerprint is presented to a site.
    pub impersonate: Option<String>,
}

impl NetworkSettings {
    pub fn validate(&self) -> Result<(), DomainError> {
        self.proxy.validate()?;
        self.cookies.validate()?;
        if let Some(target) = &self.impersonate {
            let trimmed = target.trim();
            if trimmed.is_empty() {
                return Err(invalid(
                    "network.impersonate",
                    "impersonation target must not be empty",
                ));
            }
            if trimmed.len() > MAX_IMPERSONATE_LEN {
                return Err(invalid(
                    "network.impersonate",
                    "impersonation target is too long",
                ));
            }
            if trimmed != trimmed.to_ascii_lowercase()
                || !trimmed.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
            {
                return Err(invalid(
                    "network.impersonate",
                    "impersonation target must be lowercase letters, digits, '-' or '_'",
                ));
            }
        }
        Ok(())
    }

    /// Clears the selected jar. Used when the jar it points at is removed.
    pub fn clear_cookie_jar(&mut self) {
        self.cookies.mode = CookieMode::Disabled;
        self.cookies.jar_id = None;
    }
}

fn invalid(field: &str, reason: &str) -> DomainError {
    DomainError::InvalidOption {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}
