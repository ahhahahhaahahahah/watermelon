//! Domain errors.
//!
//! Errors carry a stable machine code. The UI localizes codes; raw messages
//! are diagnostics and never the primary contract.

use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum DomainError {
    #[error("invalid state transition from {from} to {to}")]
    InvalidTransition { from: String, to: String },

    #[error("invalid source url: {reason}")]
    InvalidSourceUrl { reason: String },

    #[error("invalid template: {reason}")]
    InvalidTemplate { reason: String },

    #[error("unsafe path component: {component}")]
    UnsafePathComponent { component: String },

    #[error("invalid option: {field}: {reason}")]
    InvalidOption { field: String, reason: String },

    #[error("capability missing: {capability}")]
    CapabilityMissing { capability: String },
}

impl DomainError {
    /// Stable code exposed over IPC.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidTransition { .. } => "domain.invalid_transition",
            Self::InvalidSourceUrl { .. } => "domain.invalid_source_url",
            Self::InvalidTemplate { .. } => "domain.invalid_template",
            Self::UnsafePathComponent { .. } => "domain.unsafe_path",
            Self::InvalidOption { .. } => "domain.invalid_option",
            Self::CapabilityMissing { .. } => "capability.missing",
        }
    }
}
