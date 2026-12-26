//! The open file limit of the host (`fugue_platform::nofile`, which also starts its children under
//! the old one). `main` raises it, before there is a log and never in a test's process, which
//! cannot start a child. A limit that stays is not fatal.

use std::io;
use std::sync::OnceLock;

use fugue_platform::nofile::{raise_for_host, Change};

use crate::config::LogLevel;
use crate::log::HostLogger;

static OUTCOME: OnceLock<io::Result<Option<Change>>> = OnceLock::new();

pub(crate) fn raise() {
    OUTCOME.get_or_init(raise_for_host);
}

/// Says what [`raise`] did, once the log is open.
pub(crate) fn log(logger: &HostLogger) {
    match OUTCOME.get() {
        Some(Ok(Some(change))) => logger.log(LogLevel::Info, &format!("open file limit raised from {} to {}", change.from, change.to)),
        Some(Err(err)) => logger.log(LogLevel::Warn, &format!("raise the open file limit: {}", err.kind())),
        Some(Ok(None)) | None => {}
    }
}
