//! The host's time zone, read once at start, as the Go host reads it.

use std::time::SystemTime;

use fugue_transcript::Zone;
use jiff::tz::TimeZone;
use jiff::Timestamp;

pub(super) struct Local(TimeZone);

impl Local {
    /// The zone of the system (`TZ`, then `/etc/localtime`); UTC when there is none.
    pub(super) fn system() -> Self {
        Self(TimeZone::system())
    }
}

impl Zone for Local {
    fn offset_seconds(&self, at: SystemTime) -> i32 {
        Timestamp::try_from(at).map_or(0, |at| self.0.to_offset(at).seconds())
    }
}
