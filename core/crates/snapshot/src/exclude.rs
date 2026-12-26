//! What no snapshot takes: the deny list of the Go host, the configured extras and the protected
//! directories.

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const DIRS: [&str; 28] = [
    ".git",
    "node_modules",
    "dist",
    "build",
    "target",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".angular",
    ".parcel-cache",
    ".cache",
    "coverage",
    ".nyc_output",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".gradle",
    ".idea",
    "Pods",
    "DerivedData",
    ".terraform",
    ".direnv",
];

const FILES: [&str; 2] = [".DS_Store", "Thumbs.db"];

/// Whether a path below the work tree is on the deny list: any of its names is a denied directory
/// name (also the last one), or its last name is a denied file name.
pub(crate) fn is_denied(rel: &[u8]) -> bool {
    let rel = rel.strip_suffix(b"/").unwrap_or(rel);
    if rel.is_empty() {
        return false;
    }
    let mut last: &[u8] = rel;
    for part in rel.split(|b| *b == b'/') {
        if DIRS.iter().any(|dir| dir.as_bytes() == part) {
            return true;
        }
        last = part;
    }
    FILES.iter().any(|file| file.as_bytes() == last)
}

/// The most denied directory names taken back from the deny list in one command, and the most
/// their paths take on its command line.
const MAX_OPEN: usize = 512;
const MAX_OPEN_BYTES: usize = 64 << 10;

/// The directories under a denied name that hold files the user tracks, and whether all of them fit.
pub(crate) fn open_dirs(tracked: &HashSet<Vec<u8>>) -> (HashSet<Vec<u8>>, bool) {
    let mut open: HashSet<Vec<u8>> = HashSet::new();
    for path in tracked {
        let (mut start, mut denied) = (0, false);
        for (at, _) in path.iter().enumerate().filter(|(_, b)| **b == b'/') {
            denied = denied || denied_name(&path[start..at]);
            if denied && !open.contains(&path[..at]) {
                open.insert(path[..at].to_vec());
            }
            start = at + 1;
        }
    }
    let mut named: Vec<&Vec<u8>> = open.iter().filter(|dir| denied_name(last(dir))).collect();
    // The shallow ones stay; what is below one that does not is closed with it.
    named.sort_unstable_by_key(|dir| (dir.iter().filter(|b| **b == b'/').count(), dir.as_slice()));
    let mut bytes = 0;
    let fits = |dir: &&&Vec<u8>| {
        bytes += dir.len();
        bytes <= MAX_OPEN_BYTES
    };
    let kept = named.iter().take(MAX_OPEN).take_while(fits).count();
    let closed: HashSet<Vec<u8>> = named.into_iter().skip(kept).cloned().collect();
    if closed.is_empty() {
        return (open, true);
    }
    open.retain(|dir| {
        let above = dir.iter().enumerate().filter(|(_, b)| **b == b'/').map(|(at, _)| &dir[..at]);
        !above.chain(std::iter::once(dir.as_slice())).any(|dir| closed.contains(dir))
    });
    (open, false)
}

fn denied_name(name: &[u8]) -> bool {
    DIRS.iter().any(|dir| dir.as_bytes() == name)
}

fn last(path: &[u8]) -> &[u8] {
    path.rsplit(|b| *b == b'/').next().unwrap_or(path)
}

/// [`is_denied`], except that a directory in `open` is looked into: below it only what is denied
/// again is.
pub(crate) fn denied_unless_open(rel: &[u8], open: &HashSet<Vec<u8>>) -> bool {
    if !is_denied(rel) {
        return false;
    }
    let rel = rel.strip_suffix(b"/").unwrap_or(rel);
    let mut end = rel.len();
    loop {
        if open.contains(&rel[..end]) {
            return rel.get(end + 1..).is_some_and(is_denied);
        }
        match rel[..end].iter().rposition(|b| *b == b'/') {
            Some(at) => end = at,
            None => return true,
        }
    }
}

/// The directories no snapshot reads, whatever a work tree holds: the data directory above all.
#[derive(Default)]
pub(crate) struct Protected(Vec<PathBuf>);

impl Protected {
    /// Each directory as written and as its links resolve, also for one that does not exist yet.
    pub(crate) fn new(dirs: &[PathBuf]) -> Self {
        let mut all = Vec::with_capacity(dirs.len() * 2);
        for dir in dirs {
            all.push(dir.clone());
            if let Some(real) = resolved(dir).filter(|real| real != dir) {
                all.push(real);
            }
        }
        Self(all)
    }

    /// Whether `path`, absolute, is one of them or inside one.
    pub(crate) fn covers(&self, path: &Path) -> bool {
        self.0.iter().any(|dir| path.starts_with(dir))
    }

    /// The protected directories below `tree`, relative to it.
    pub(crate) fn below(&self, tree: &Path) -> Vec<Vec<u8>> {
        let below = self.0.iter().filter_map(|dir| dir.strip_prefix(tree).ok());
        below.map(|rel| rel.as_os_str().as_bytes().to_vec()).filter(|rel| !rel.is_empty()).collect()
    }
}

/// `dir` with the links of its nearest existing parent resolved.
fn resolved(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find_map(|parent| {
        let real = std::fs::canonicalize(parent).ok()?;
        Some(real.join(dir.strip_prefix(parent).ok()?))
    })
}

/// `path` with the characters gitignore gives a meaning escaped, anchored at the work tree.
fn anchored(path: &[u8]) -> OsString {
    let mut out = vec![b'/'];
    for &b in path {
        if matches!(b, b'*' | b'?' | b'[' | b']' | b'\\' | b' ') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b'/');
    OsString::from_vec(out)
}

/// The patterns handed to git's `-x`, in the order of the Go host, then the protected directories.
/// The `open` directories are taken back from the deny list before the configured extras.
pub(crate) fn patterns(extra: &[String], protected: &[Vec<u8>], open: &HashSet<Vec<u8>>) -> Vec<OsString> {
    let dirs = DIRS.iter().map(|dir| OsString::from(format!("{dir}/")));
    let files = FILES.iter().map(OsString::from);
    let back = open.iter().filter(|dir| denied_name(last(dir))).map(|dir| {
        let mut pattern = OsString::from("!");
        pattern.push(anchored(dir));
        pattern
    });
    let extra = extra.iter().map(|raw| raw.trim()).filter(|raw| !raw.is_empty()).map(OsString::from);
    dirs.chain(files).chain(back).chain(extra).chain(protected.iter().map(|path| anchored(path))).collect()
}
