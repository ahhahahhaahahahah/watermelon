//! Engine errors.
//!
//! Every failure carries a stable kind so retries, UI messages and diagnostics
//! do not depend on parsing human text.

use std::fmt;

use watermelon_domain::{EngineErrorInfo, EngineErrorKind};

#[derive(Debug, Clone)]
pub struct EngineError {
    pub info: EngineErrorInfo,
}

impl EngineError {
    pub fn new(kind: EngineErrorKind, message: impl Into<String>) -> Self {
        Self {
            info: EngineErrorInfo {
                kind,
                message: message.into(),
                detail: None,
                exit_code: None,
            },
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.info.detail = Some(detail.into());
        self
    }

    pub fn with_exit_code(mut self, code: Option<i32>) -> Self {
        self.info.exit_code = code;
        self
    }

    pub fn canceled() -> Self {
        Self::new(EngineErrorKind::Canceled, "operation canceled")
    }

    pub fn kind(&self) -> EngineErrorKind {
        self.info.kind
    }

    pub fn is_transient(&self) -> bool {
        self.info.kind.is_transient()
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {}",
            self.info.kind.as_str(),
            self.info.message
        )
    }
}

impl std::error::Error for EngineError {}

impl From<watermelon_ports::ProcessError> for EngineError {
    fn from(error: watermelon_ports::ProcessError) -> Self {
        let message = error.to_string();
        Self::new(EngineErrorKind::ProcessMissing, message)
    }
}
