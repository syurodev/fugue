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

    /// 2: right in a named folder; 1: somewhere below one; 0: in none. `shown` starts with the root's name or is
    /// the path as recorded, `whole` is absolute.
    pub(super) fn rank(&self, shown: &str, whole: &str) -> u8 {
        let (shown, whole) = (format!("/{}", composed(shown)), composed(whole));
        let of = |(absolute, folder): &(bool, String)| {
            let (path, folder) = match absolute {
                true => (whole.as_ref(), format!("{folder}/")),
                false => (shown.as_str(), format!("/{folder}/")),
            };
            let right = path.ends_with(&format!("{folder}{}", self.name));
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
