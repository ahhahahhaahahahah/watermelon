//! Tool version comparison.
//!
//! The toolchain resolves the newest published release of every tool at install
//! time, so an installed engine can be newer than the build the adapter was
//! validated against. A version below the minimum lacks features the adapter
//! relies on and is rejected. A newer version is accepted: blocking it would
//! deny the user upstream fixes and would tie the toolchain to application
//! releases, which the channel must not do.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionKey {
    raw: String,
    parts: Vec<u64>,
}

impl VersionKey {
    /// Parses a dotted numeric version such as `2026.12.06`.
    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.is_empty() || trimmed.len() > 64 {
            return None;
        }
        let parts: Vec<u64> = trimmed
            .split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()?;
        if parts.is_empty() || parts.len() > 8 {
            return None;
        }
        Some(Self {
            raw: trimmed.to_string(),
            parts,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

impl PartialOrd for VersionKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for VersionKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.parts.len().max(other.parts.len());
        for index in 0..length {
            let left = self.parts.get(index).copied().unwrap_or(0);
            let right = other.parts.get(index).copied().unwrap_or(0);
            match left.cmp(&right) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        Ordering::Equal
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionCompatibility {
    Compatible,
    TooOld { installed: String, minimum: String },
    Untested { installed: String, tested: String },
    Unreadable { installed: String },
}

impl VersionCompatibility {
    /// Whether the toolchain may be installed and used.
    ///
    /// Only a version below the supported minimum is rejected. A newer or
    /// unparsable version keeps working; the adapter reports it as a warning
    /// instead of refusing the update.
    pub fn is_supported(&self) -> bool {
        !matches!(self, Self::TooOld { .. })
    }

    /// Whether the version differs from the one the adapter was validated on.
    pub fn is_untested(&self) -> bool {
        matches!(self, Self::Untested { .. } | Self::Unreadable { .. })
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Compatible => "toolchain.compatible",
            Self::TooOld { .. } => "toolchain.too_old",
            Self::Untested { .. } => "toolchain.untested",
            Self::Unreadable { .. } => "toolchain.unreadable_version",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Compatible => "compatible".to_string(),
            Self::TooOld { installed, minimum } => format!(
                "installed version {installed} is below the supported minimum {minimum}"
            ),
            Self::Untested { installed, tested } => format!(
                "installed version {installed} is newer than the validated version {tested}; it is used as is"
            ),
            Self::Unreadable { installed } => {
                format!("installed version `{installed}` cannot be compared; it is used as is")
            }
        }
    }
}

/// Compares an installed tool version against the adapter range.
pub fn check_version(installed: &str, minimum: &str, tested: &str) -> VersionCompatibility {
    let Some(installed_key) = VersionKey::parse(installed) else {
        return VersionCompatibility::Unreadable {
            installed: installed.to_string(),
        };
    };
    let Some(minimum_key) = VersionKey::parse(minimum) else {
        return VersionCompatibility::Unreadable {
            installed: installed.to_string(),
        };
    };
    let Some(tested_key) = VersionKey::parse(tested) else {
        return VersionCompatibility::Unreadable {
            installed: installed.to_string(),
        };
    };
    if installed_key < minimum_key {
        return VersionCompatibility::TooOld {
            installed: installed.to_string(),
            minimum: minimum.to_string(),
        };
    }
    if installed_key > tested_key {
        return VersionCompatibility::Untested {
            installed: installed.to_string(),
            tested: tested.to_string(),
        };
    }
    VersionCompatibility::Compatible
}
