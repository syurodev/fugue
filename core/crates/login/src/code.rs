//! A pasted code: what it may be, and the memory of the commands that sent one.

use std::collections::VecDeque;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use tokio::time::Instant;

/// The longest pasted code.
const MAX_CODE_BYTES: usize = 1024;
const CAPACITY: usize = 1024;
const TTL: Duration = Duration::from_secs(10 * 60);
/// A command id or a login id longer than this is refused: both are kept, so the memory of the
/// commands is bounded.
pub(crate) const MAX_ID_BYTES: usize = 128;

/// Printable ASCII, at most 1 KiB, so that it is one line of stdin.
pub(crate) fn validate(code: &Secret<String>) -> Result<(), Error> {
    let refuse = |message: &'static str| Err(Error::new(Code::InvalidArgument, message));
    let bytes = code.reveal().as_bytes();
    if bytes.is_empty() {
        return refuse("login code is required");
    }
    if bytes.len() > MAX_CODE_BYTES {
        return refuse("login code exceeds 1 KiB limit");
    }
    if !bytes.iter().all(|b| (0x20..=0x7e).contains(b)) {
        return refuse("login code must contain printable ASCII only");
    }
    Ok(())
}

struct Entry {
    command_id: String,
    principal: String,
    login_id: String,
    /// The code and message of a failure.
    failed: Option<(Code, String)>,
    at: Instant,
}

/// The answers of the commands already run, oldest first.
#[derive(Default)]
pub(crate) struct Dedup(VecDeque<Entry>);

impl Dedup {
    /// The first answer of `command_id`, if it ran.
    pub(crate) fn replay(&mut self, command_id: &str, principal: &str, login_id: &str) -> Option<Result<(), Error>> {
        let now = Instant::now();
        while self.0.front().is_some_and(|e| now.duration_since(e.at) > TTL) {
            self.0.pop_front();
        }
        let held = self.0.iter().find(|e| e.command_id == command_id)?;
        Some(if held.principal != principal {
            Err(Error::new(Code::PermissionDenied, "login belongs to another principal"))
        } else if held.login_id != login_id {
            Err(Error::new(Code::InvalidArgument, "command_id was previously used with a different login_id"))
        } else {
            held.failed.clone().map_or(Ok(()), |(code, message)| Err(Error::new(code, message)))
        })
    }

    pub(crate) fn remember(&mut self, command_id: String, principal: String, login_id: String, answer: &Result<(), Error>) {
        if self.0.len() >= CAPACITY {
            self.0.pop_front();
        }
        let failed = answer.as_ref().err().map(|e| fugue_platform::errcode::expose(e));
        self.0.push_back(Entry { command_id, principal, login_id, failed, at: Instant::now() });
    }
}
