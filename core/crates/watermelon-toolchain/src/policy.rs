//! Toolchain resolution policy.
//!
//! The policy is compiled into the binary and answers one question: where does
//! each tool come from. Versions are never pinned here; they are resolved from
//! the upstream release channel at install time, so the toolchain moves
//! independently of application releases.
//!
//! Asset selection is expressed with explicit prefix, suffix, contains and exact
//! constraints instead of a regular expression. The set is small and fixed, and
//! a plain matcher cannot be tricked by a pattern that silently matches an
//! unrelated asset.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::manifest::ComponentRole;

/// Policy document embedded at build time.
const POLICY: &str = include_str!("../policy.json");

#[derive(Debug, Clone, Deserialize)]
pub struct ToolchainPolicy {
    pub python_series: String,
    pub python: GithubComponent,
    pub ffmpeg: GithubComponent,
    pub deno: GithubComponent,
    pub aria2: GithubComponent,
    /// Python packages resolved to the newest stable release by pip.
    pub requirements: Vec<String>,
    #[serde(default)]
    pub license_overrides: BTreeMap<String, String>,
    #[serde(default)]
    pub source_overrides: BTreeMap<String, String>,
}

/// One component published as a GitHub release asset.
#[derive(Debug, Clone, Deserialize)]
pub struct GithubComponent {
    pub id: String,
    pub role: ComponentRole,
    pub repository: String,
    pub executable: String,
    pub license: String,
    pub source_url: String,
    #[serde(default)]
    pub asset_prefix: Option<String>,
    #[serde(default)]
    pub asset_suffix: Option<String>,
    #[serde(default)]
    pub asset_contains: Option<String>,
    #[serde(default)]
    pub asset_exact: Option<String>,
}

impl GithubComponent {
    /// True when the release asset name describes this component.
    ///
    /// Every declared constraint must hold. A component without any constraint
    /// is rejected when the policy is loaded, so `matches` is never called with
    /// an empty rule set.
    pub fn matches(&self, name: &str) -> bool {
        if let Some(exact) = &self.asset_exact {
            return name == exact;
        }
        if let Some(prefix) = &self.asset_prefix {
            if !name.starts_with(prefix) {
                return false;
            }
        }
        if let Some(suffix) = &self.asset_suffix {
            if !name.ends_with(suffix) {
                return false;
            }
        }
        if let Some(contains) = &self.asset_contains {
            if !name.contains(contains) {
                return false;
            }
        }
        true
    }

    fn validate(&self) -> Result<(), String> {
        let constrained = self.asset_exact.is_some()
            || self.asset_prefix.is_some()
            || self.asset_suffix.is_some()
            || self.asset_contains.is_some();
        if !constrained {
            return Err(format!(
                "component `{}` declares no asset constraint",
                self.id
            ));
        }
        if self.repository.trim().is_empty() {
            return Err(format!("component `{}` has no repository", self.id));
        }
        if self.executable.trim().is_empty() {
            return Err(format!("component `{}` has no executable", self.id));
        }
        Ok(())
    }
}

impl ToolchainPolicy {
    /// Parses and validates the embedded policy.
    pub fn load() -> Result<Self, String> {
        let mut policy: Self =
            serde_json::from_str(POLICY).map_err(|error| format!("policy is invalid: {error}"))?;
        // Package names are compared with PEP 503 normalization, so the
        // override maps are stored under normalized keys once.
        policy.license_overrides = policy
            .license_overrides
            .into_iter()
            .map(|(key, value)| (normalize(&key), value))
            .collect();
        policy.source_overrides = policy
            .source_overrides
            .into_iter()
            .map(|(key, value)| (normalize(&key), value))
            .collect();
        for component in [&policy.python, &policy.ffmpeg, &policy.deno, &policy.aria2] {
            component.validate()?;
        }
        if policy.python_series.trim().is_empty() {
            return Err("policy declares no python series".to_string());
        }
        let expected_prefix = format!("cpython-{}.", policy.python_series);
        match &policy.python.asset_prefix {
            Some(prefix) if prefix.starts_with(&expected_prefix) => {}
            _ => {
                return Err(format!(
                    "python asset prefix must start with `{expected_prefix}`"
                ))
            }
        }
        if policy.requirements.is_empty() {
            return Err("policy declares no python packages".to_string());
        }
        if !policy
            .requirements
            .iter()
            .any(|name| normalize(name) == "yt-dlp")
        {
            return Err("policy must include yt-dlp".to_string());
        }
        Ok(policy)
    }

    /// Components in installation order.
    pub fn components(&self) -> [&GithubComponent; 4] {
        [&self.python, &self.ffmpeg, &self.deno, &self.aria2]
    }

    pub fn license_for(&self, package: &str) -> String {
        self.license_overrides
            .get(&normalize(package))
            .cloned()
            .unwrap_or_else(|| "see repository".to_string())
    }

    pub fn source_for(&self, package: &str) -> String {
        self.source_overrides
            .get(&normalize(package))
            .cloned()
            .unwrap_or_else(|| "https://pypi.org".to_string())
    }
}

/// PEP 503 normalization: comparisons must not depend on `-`, `_` or `.`.
pub fn normalize(name: &str) -> String {
    name.to_lowercase().replace(['-', '_', '.'], "-")
}
