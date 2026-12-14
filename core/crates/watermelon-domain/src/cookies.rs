//! Cookie jar metadata and Netscape cookie file parsing.
//!
//! Cookie values are secrets and never reach this module: the core stores the
//! encrypted jar in the vault, and only metadata is kept in the database. The
//! parser reads the Netscape format that yt-dlp and every browser export use,
//! so an imported file and an extracted file follow exactly the same rules.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::CookieJarId;

const MAX_COOKIES: usize = 200_000;
const MAX_DOMAIN_LEN: usize = 255;
const MAX_PATH_LEN: usize = 1024;
const MAX_NAME_LEN: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CookieBrowser {
    Chrome,
    Edge,
    Firefox,
    Brave,
    Chromium,
    Opera,
    Vivaldi,
}

impl CookieBrowser {
    pub const ALL: [CookieBrowser; 7] = [
        Self::Chrome,
        Self::Edge,
        Self::Firefox,
        Self::Brave,
        Self::Chromium,
        Self::Opera,
        Self::Vivaldi,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Firefox => "firefox",
            Self::Brave => "brave",
            Self::Chromium => "chromium",
            Self::Opera => "opera",
            Self::Vivaldi => "vivaldi",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "chrome" => Self::Chrome,
            "edge" => Self::Edge,
            "firefox" => Self::Firefox,
            "brave" => Self::Brave,
            "chromium" => Self::Chromium,
            "opera" => Self::Opera,
            "vivaldi" => Self::Vivaldi,
            _ => return None,
        })
    }
}

/// Where a jar came from. A browser extraction can be repeated; an imported
/// file cannot, so the source is part of the jar metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CookieJarSource {
    Browser {
        browser: CookieBrowser,
        profile: Option<String>,
    },
    Import,
}

impl CookieJarSource {
    pub fn describe(&self) -> String {
        match self {
            Self::Browser { browser, profile } => match profile {
                Some(profile) if !profile.is_empty() => {
                    format!("{} ({profile})", browser.as_str())
                }
                _ => browser.as_str().to_string(),
            },
            Self::Import => "import".to_string(),
        }
    }

    /// Browser and profile a repeated collection would read.
    ///
    /// A browser source can be refreshed in place: collecting the same profile
    /// again produces a newer view of the same session, so it updates the
    /// existing jar instead of adding a second one. An imported file has no
    /// source to read again and returns `None`.
    pub fn browser_target(&self) -> Option<(CookieBrowser, Option<String>)> {
        match self {
            Self::Browser { browser, profile } => Some((
                *browser,
                profile
                    .as_ref()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
            )),
            Self::Import => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieJar {
    pub id: CookieJarId,
    pub source: CookieJarSource,
    /// Distinct cookie domains, sorted. Shown to the user before use.
    pub domains: Vec<String>,
    pub cookie_count: u32,
    pub collected_at: DateTime<Utc>,
    /// Latest expiry across the jar. `None` means every cookie is a session
    /// cookie and the jar stays valid until the site invalidates it.
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCookie {
    pub domain: String,
    pub path: String,
    pub name: String,
    pub secure: bool,
    pub http_only: bool,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedCookieJar {
    pub cookies: Vec<ParsedCookie>,
}

impl ParsedCookieJar {
    /// Parses a Netscape cookie file.
    ///
    /// The format has seven tab-separated fields. A line starting with
    /// `#HttpOnly_` is a cookie with the HTTP-only flag; any other line that
    /// starts with `#` is a comment. Duplicate `domain/path/name` triples are
    /// collapsed, and the last definition wins, matching browser behavior.
    pub fn parse_netscape(raw: &str) -> Result<Self, DomainError> {
        let mut cookies: BTreeMap<(String, String, String), ParsedCookie> = BTreeMap::new();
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
                return Err(parse_error(index, "expected seven tab separated fields"));
            }
            let domain = normalize_domain(fields[0])
                .ok_or_else(|| parse_error(index, "invalid cookie domain"))?;
            parse_flag(fields[1]).ok_or_else(|| parse_error(index, "invalid subdomain flag"))?;
            let path = normalize_path(fields[2])
                .ok_or_else(|| parse_error(index, "invalid cookie path"))?;
            let secure =
                parse_flag(fields[3]).ok_or_else(|| parse_error(index, "invalid secure flag"))?;
            let expires = fields[4]
                .trim()
                .parse::<i64>()
                .map_err(|_| parse_error(index, "invalid expiry"))?;
            let name = fields[5].trim();
            if name.is_empty() || name.len() > MAX_NAME_LEN {
                return Err(parse_error(index, "invalid cookie name"));
            }
            let expires_at = if expires > 0 {
                DateTime::from_timestamp(expires, 0)
            } else {
                None
            };
            if expires > 0 && expires_at.is_none() {
                return Err(parse_error(index, "expiry is out of range"));
            }
            cookies.insert(
                (domain.clone(), path.clone(), name.to_string()),
                ParsedCookie {
                    domain,
                    path,
                    name: name.to_string(),
                    secure,
                    http_only,
                    expires_at,
                },
            );
            if cookies.len() > MAX_COOKIES {
                return Err(parse_error(index, "cookie jar is too large"));
            }
        }
        Ok(Self {
            cookies: cookies.into_values().collect(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    /// Distinct domains, sorted. The leading dot is removed by the parser.
    pub fn domains(&self) -> Vec<String> {
        let mut domains: Vec<String> = self
            .cookies
            .iter()
            .map(|cookie| cookie.domain.clone())
            .collect();
        domains.sort();
        domains.dedup();
        domains
    }

    pub fn expires_at(&self) -> Option<DateTime<Utc>> {
        self.cookies
            .iter()
            .filter_map(|cookie| cookie.expires_at)
            .max()
    }
}

fn parse_error(line: usize, reason: &str) -> DomainError {
    DomainError::InvalidOption {
        field: "network.cookies".to_string(),
        reason: format!("line {}: {reason}", line + 1),
    }
}

fn parse_flag(value: &str) -> Option<bool> {
    match value.trim().to_ascii_uppercase().as_str() {
        "TRUE" => Some(true),
        "FALSE" => Some(false),
        _ => None,
    }
}

/// Normalizes a cookie domain: lower case, no leading dot, no whitespace.
fn normalize_domain(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let trimmed = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if trimmed.is_empty() || trimmed.len() > MAX_DOMAIN_LEN {
        return None;
    }
    if trimmed
        .chars()
        .any(|character| character.is_whitespace() || matches!(character, '/' | '\\' | ':' | '@'))
    {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

fn normalize_path(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PATH_LEN || !trimmed.starts_with('/') {
        return None;
    }
    Some(trimmed.to_string())
}
