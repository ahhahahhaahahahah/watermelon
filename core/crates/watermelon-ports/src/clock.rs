//! Clock port.
//!
//! Time is injected so tests and simulations can control it and so no service
//! reads the system clock directly.

use chrono::{DateTime, Utc};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}
