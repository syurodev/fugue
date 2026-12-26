//! One open file and a look at it: everything of the open files that reads the file system, away
//! from the sets of [`super::OpenFiles`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::format::FileStamp;
use super::read::FILE_READ_MAX_BYTES;
use super::watch::OpenFileRef;
use crate::config;
use crate::fsys::{self, Identity};

/// Size and time of a file; `None` when there is no such file.
pub(super) type State = Option<(u64, i64)>;

/// Where one open file is and what may not be passed on the way to it.
#[derive(Clone)]
pub(super) struct Place {
    pub root: PathBuf,
    pub names: Vec<std::ffi::OsString>,
    /// The directories no look goes through, identified at each look: one may be made later.
    pub unreadable: Arc<[PathBuf]>,
}

/// What a look found.
pub(super) struct Found {
    pub state: State,
    /// The hash of the content, empty for what is not hashed.
    pub version: String,
}

impl Place {
    pub fn written(&self) -> PathBuf {
        let mut path = self.root.clone();
        path.extend(&self.names);
        path
    }

    /// The file as the links inside its root resolve it, never outside the root.
    pub fn resolve(&self) -> Option<(fsys::Place, PathBuf)> {
        let place = fsys::walk(&self.root, self.names.clone()).ok()?;
        let unreadable: Vec<Identity> = self.unreadable.iter().filter_map(|dir| fsys::path_identity(dir)).collect();
        if !place.identified() || place.passes_through(&unreadable) {
            return None;
        }
        let resolved = self.root.join(place.relative());
        Some((place, resolved))
    }

    pub fn found(&self, place: Option<&fsys::Place>, hash: bool) -> Found {
        let read = || {
            let (mut file, stat) = place?.open_regular().ok()?;
            let stamp = FileStamp::of(&stat);
            let mut version = String::new();
            if hash && stamp.size <= FILE_READ_MAX_BYTES as u64 {
                if let Ok(raw) = fsys::read_up_to(&mut file, FILE_READ_MAX_BYTES + 1) {
                    if raw.len() <= FILE_READ_MAX_BYTES {
                        version = config::hash(&raw);
                    }
                }
            }
            Some(Found { state: Some((stamp.size, stamp.mtime_ns)), version })
        };
        read().unwrap_or(Found { state: None, version: String::new() })
    }
}

#[derive(Clone)]
pub(super) struct Watched {
    pub place: Place,
    pub state: State,
    /// The hash of the content last seen, empty for what is not hashed.
    pub version: String,
    /// The path the links lead to, as last seen.
    pub resolved: Option<PathBuf>,
    /// Report the next look even if nothing changed.
    pub force: bool,
    /// Check the next look by content.
    pub dirty: bool,
    /// Check the next look by size and time.
    pub check: bool,
    /// Tells this entry from one that replaces it.
    pub serial: u64,
}

/// One file to look at, away from the sets.
pub struct Look {
    pub(super) file: OpenFileRef,
    pub(super) watched: Watched,
}

/// What one [`Look`] found, for [`OpenFiles::apply`].
pub struct Looked {
    pub(super) file: OpenFileRef,
    pub(super) serial: u64,
    pub(super) force: bool,
    pub(super) resolved: Option<PathBuf>,
    /// `None` when size and time showed nothing to read.
    pub(super) found: Option<Found>,
}

impl Look {
    /// Reads the file system.
    pub fn run(self) -> Looked {
        let Self { file, watched } = self;
        let place = watched.place.resolve();
        let (place, resolved) = match &place {
            Some((place, resolved)) => (Some(place), Some(resolved.clone())),
            None => (None, None),
        };
        // A notification is checked by content: a write can keep the size and the time.
        let by_content = watched.force || watched.dirty || watched.place.found(place, false).state != watched.state;
        // One look gives all of a change.
        let found = by_content.then(|| watched.place.found(place, true));
        Looked { file, serial: watched.serial, force: watched.force, resolved, found }
    }
}

/// One file of a set that was read and is to be taken in.
pub(super) struct Fresh {
    pub place: Place,
    /// `None` for a file that was watched already, which keeps what is known of it.
    pub seen: Option<(Found, Option<PathBuf>)>,
}

/// A window's set as [`OpenFiles::plan`] read it.
#[derive(Default)]
pub struct Plan {
    pub(super) ordered: Vec<OpenFileRef>,
    pub(super) fresh: HashMap<OpenFileRef, Fresh>,
}

impl Plan {
    /// A file of the set that was not read, its workspace not answering: it stays in the set if it
    /// is watched already, and is left out otherwise.
    pub fn keep(&mut self, file: OpenFileRef) {
        if !self.ordered.contains(&file) {
            self.ordered.push(file);
        }
    }

    /// Adds what was read for other files of the same set, those of another workspace.
    pub fn add(&mut self, other: Self) {
        self.ordered.extend(other.ordered);
        self.fresh.extend(other.fresh);
    }
}
