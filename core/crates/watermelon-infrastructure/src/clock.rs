//! System clock implementation.

use chrono::{DateTime, Utc};
use watermelon_ports::Clock;

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}
