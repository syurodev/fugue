//! How the names and folders a transcript writes compare with paths on disk (FUG-710). Disks and messages spell
//! an accented letter differently (NFD and NFC), so both sides are composed first.

use std::borrow::Cow;

use unicode_normalization::UnicodeNormalization;

use crate::paths::expand_home;

fn composed(text: &str) -> Cow<'_, str> {
    match text.is_ascii() {
        true => Cow::Borrowed(text),
        false => Cow::Owned(text.nfc().collect()),
    }
}

/// Whether `path` ends with `name` on whole parts.
pub fn ends_with_parts(path: &str, name: &str) -> bool {
    let (path, name) = (composed(path), composed(name));
    path.strip_suffix(name.as_ref()).is_some_and(|head| head.is_empty() || head.ends_with('/'))
}

/// `name` as parts below a folder; `None` when it is not one that can be looked for elsewhere.
pub(super) fn plain(name: &str) -> Option<&str> {
    let mut name = name;
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    let odd = name.starts_with(['/', '~']) || name.split('/').any(|part| matches!(part, "" | "." | ".."));
    (!odd).then_some(name)
}

/// The folders a message names, ready to rank paths by.
pub(super) struct Folders {
    /// Whether each is absolute, and its composed text.
    folders: Vec<(bool, String)>,
    name: String,
}

impl Folders {
    pub(super) fn new<'a>(folders: impl Iterator<Item = &'a String>, name: &str, home: &str) -> Self {
        let folder = |folder: &String| {
            let folder = folder.trim_end_matches('/');
            match folder.starts_with(['/', '~']) {
                true => (true, composed(&expand_home(folder, home)).into_owned()),
                false => (false, composed(plain(folder).unwrap_or_default()).into_owned()),
            }
        };
        let folders = folders.map(folder).filter(|(_, folder)| !folder.is_empty()).collect();
        Self { folders, name: composed(name).into_owned() }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// The greater, the nearer. First 2: right in a named folder; 1: somewhere below one; 0: in none. Then the
    /// folders its path and a named folder start alike with, so that a file beside the named folder leads the
    /// namesakes of other places and is not the one a cut list leaves out. `shown` starts with the root's name or
    /// is the path as recorded, `whole` is absolute.
    pub(super) fn rank(&self, shown: &str, whole: &str) -> (u8, usize) {
        (self.within(shown, whole), self.alike(shown, whole))
    }

    fn alike(&self, shown: &str, whole: &str) -> usize {
        let (shown, whole) = (composed(shown), composed(whole));
        let shared = |path: &str, folder: &str| {
            let parts = path.rsplit_once('/').map_or("", |(folders, _)| folders).split('/');
            parts.zip(folder.split('/')).take_while(|(a, b)| a == b).count()
        };
        let of = |(absolute, folder): &(bool, String)| match absolute {
            true => shared(&whole, folder),
            // A folder is counted from the root as often as from above it.
            false => shared(&shown, folder).max(shown.split_once('/').map_or(0, |(_, below)| shared(below, folder))),
        };
        self.folders.iter().map(of).max().unwrap_or(0)
    }

    fn within(&self, shown: &str, whole: &str) -> u8 {
        let (shown, whole) = (format!("/{}", composed(shown)), composed(whole));
        let of = |(absolute, folder): &(bool, String)| {
            let (path, folder) = match absolute {
                true => (whole.as_ref(), format!("{folder}/")),
                false => (shown.as_str(), format!("/{folder}/")),
            };
            let joined = format!("{folder}{}", self.name);
            // An absolute folder is one place: the same parts further down another are not it.
            let right = if *absolute { path == joined } else { path.ends_with(&joined) };
            let below = match absolute {
                true => path.starts_with(&folder),
                false => path.contains(&folder),
            };
            match (right, below) {
                (true, _) => 2,
                (false, true) => 1,
                (false, false) => 0,
            }
        };
        self.folders.iter().map(of).max().unwrap_or(0)
    }
}
