//! The files of a workspace's roots. A path is resolved below the open root directory, and what
//! was checked is the descriptor that is read or written.

mod format;
mod ignore;
mod image;
mod list;
mod local;
mod look;
mod named;
mod rank;
mod read;
mod search;
mod target;
mod watch;
mod write;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

pub use format::{editable_text, language_hint, FileFormat, FileStamp, LineEnding};
pub use image::{Image, ImageInfo, IMAGE_MAX_BYTES};
pub use list::{DirEntry, DIR_LIST_MAX};
pub use local::{open_action, LocalContent, LocalFile, OpenAction};
pub use look::{Look, Looked, Plan};
pub use named::{NamedFile, NamedHits, NAMED_FOLDERS, NAMED_FOUND, NAMED_TOUCHED};
pub use rank::ends_with_parts;
pub use read::{FileRead, ReadOnly, FILE_HASH_MAX_BYTES, FILE_READ_MAX_BYTES};
pub use search::{FileIndex, FileMatch, FindResult};
pub use watch::{FileChange, OpenFileRef, OpenFiles, OPEN_FILES_MAX};

#[cfg(test)]
pub(crate) mod internals {
    pub(crate) use super::format::{decode_editable, encode_editable};
    pub(crate) use super::ignore::Stack as IgnoreStack;
    pub(crate) use super::search::{query_tokens, score_path};
}

/// One lock per path, held while a save checks and replaces it. A lock lives only while a writer
/// holds or awaits it.
#[derive(Default)]
pub(crate) struct PathLocks(Mutex<HashMap<String, Arc<Mutex<()>>>>);

impl PathLocks {
    pub(crate) fn with<T>(&self, key: &str, run: impl FnOnce() -> T) -> T {
        let lock = Arc::clone(self.0.lock().unwrap_or_else(PoisonError::into_inner).entry(key.to_owned()).or_default());
        let out = {
            let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
            run()
        };
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // The map and this call are the only holders: nobody is waiting.
        if Arc::strong_count(&lock) == 2 {
            all.remove(key);
        }
        out
    }
}
