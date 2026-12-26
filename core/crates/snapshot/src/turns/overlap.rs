//! Which turns of different sessions were open on one directory at the same time: the diff of such
//! a turn may hold the other session's work.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Turn {
    session: String,
    turn: String,
}

/// The open turns per working directory. A turn never overlaps another of its own session.
#[derive(Default)]
pub struct Overlaps(Mutex<HashMap<PathBuf, HashMap<Turn, bool>>>);

/// The key of a directory: its path cleaned of `.` and `..`. The file system is not asked: the
/// callers name real paths, and a hung mount must not hold the one who marks a turn.
fn key(dir: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in dir.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl Overlaps {
    /// Opens a turn on `dirs`, marking it and every turn of another session it meets there.
    pub fn begin<P: AsRef<Path>>(&self, dirs: &[P], session: &str, turn: &str) {
        let dirs = dirs.iter().map(AsRef::as_ref).filter(|dir| !dir.as_os_str().is_empty());
        let keys: Vec<PathBuf> = dirs.map(key).collect();
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = Turn { session: session.to_owned(), turn: turn.to_owned() };
        for dir in keys {
            let mut met = false;
            // A directory and one inside it hold the same files.
            let shared = open.iter_mut().filter(|(at, _)| at.starts_with(&dir) || dir.starts_with(at));
            for (other, overlapped) in shared.flat_map(|(_, turns)| turns.iter_mut()) {
                if other.session != session {
                    (*overlapped, met) = (true, true);
                }
            }
            open.entry(dir).or_default().insert(own.clone(), met);
        }
    }

    /// Closes a turn and reports whether it was overlapped on any of its directories.
    pub fn end(&self, session: &str, turn: &str) -> bool {
        let own = Turn { session: session.to_owned(), turn: turn.to_owned() };
        let mut overlapped = false;
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, turns| {
            overlapped |= turns.remove(&own).unwrap_or(false);
            !turns.is_empty()
        });
        overlapped
    }

    /// Closes every turn of a session, for one that never ended.
    pub fn end_session(&self, session: &str) {
        let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, turns| {
            turns.retain(|turn, _| turn.session != session);
            !turns.is_empty()
        });
    }

    /// The open turns, for tests that check nothing is left behind.
    pub fn open_count(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).values().map(HashMap::len).sum()
    }
}
