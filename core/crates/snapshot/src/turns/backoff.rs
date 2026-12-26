//! The directories that used up a time cap are left out of turns for a while, longer each time, so
//! that one of them does not add the cap to every message sent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use crate::error::{Error, Result};

const FIRST: Duration = Duration::from_secs(60);
const LONGEST: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub(crate) struct Backoff(Mutex<HashMap<PathBuf, (SystemTime, u32)>>);

impl Backoff {
    fn all(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, (SystemTime, u32)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The reason `dir` is left alone at `now`, as an error for the host to log.
    pub(crate) fn check(&self, dir: &Path, now: SystemTime) -> Result<()> {
        let held = self.all().get(dir).copied();
        let Some((left, strikes)) = held.and_then(|(until, strikes)| Some((until.duration_since(now).ok()?, strikes))) else {
            return Ok(());
        };
        if left.is_zero() {
            return Ok(());
        }
        let why = format!(
            "snapshot: the directory is left out: it used up the time cap {strikes} time(s) in a row, next try in {} s",
            left.as_secs().max(1)
        );
        Err(Error::new(fugue_platform::errcode::Code::Unavailable, why))
    }

    pub(crate) fn strike(&self, dir: &Path, now: SystemTime) {
        let mut all = self.all();
        let entry = all.entry(dir.to_path_buf()).or_insert((now, 0));
        let wait = FIRST.saturating_mul(1 << entry.1.min(8)).min(LONGEST);
        *entry = (now + wait, entry.1 + 1);
    }

    pub(crate) fn clear(&self, dir: &Path) {
        self.all().remove(dir);
    }
}
