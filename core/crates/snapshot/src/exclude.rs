//! What no snapshot takes: the deny list of the Go host, the configured extras and the protected
//! directories.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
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

/// The places no snapshot reads, whatever a work tree holds: the data directory above all. It is
/// made for one call, with the links as they are then.
#[derive(Default)]
pub(crate) struct Protected {
    places: Vec<PathBuf>,
    /// The home directory, as written and as its links resolve.
    homes: Vec<PathBuf>,
    /// Where the links among the dot entries at the top of the home lead.
    linked: Vec<PathBuf>,
    /// Those links could not be read: what they lead to is not known.
    unknown: bool,
}

impl Protected {
    /// Each directory as written and as its links resolve, also for one that does not exist yet.
    /// It reads the file system.
    pub(crate) fn new(dirs: &[PathBuf], home: Option<&Path>) -> Self {
        let homes = home.map(|home| both(&[home.to_path_buf()])).unwrap_or_default();
        Self { places: both(dirs), homes, linked: Vec::new(), unknown: false }
    }

    /// Whether a snapshot of one of `roots` would hide anything of a home, so that the links of
    /// its dot entries have to be followed.
    pub(crate) fn reaches_home(&self, roots: &[&Path]) -> bool {
        roots.iter().any(|root| self.homes_in(root).next().is_some())
    }

    /// Takes where the links of the home's dot entries lead, as [`dot_links`] read it.
    pub(crate) fn link(&mut self, linked: std::io::Result<Vec<PathBuf>>) {
        match linked {
            Ok(linked) => self.linked = linked,
            Err(_) => self.unknown = true,
        }
    }

    /// Whether a snapshot of `root` cannot tell what to leave out: it holds a home whose links could
    /// not be read. Nothing of such a root is read.
    pub(crate) fn blind(&self, root: &Path) -> bool {
        self.unknown && self.homes_in(root).next().is_some()
    }

    /// Whether `path`, absolute, is one of the places or inside one.
    pub(crate) fn covers(&self, path: &Path) -> bool {
        self.places.iter().any(|dir| path.starts_with(dir))
    }

    /// The homes that are `root` or below it.
    fn homes_in<'a>(&'a self, root: &'a Path) -> impl Iterator<Item = &'a PathBuf> {
        self.homes.iter().filter(move |home| home.starts_with(root))
    }

    /// Whether a snapshot of `root` leaves out `path`, inside it: one of the places or, when `root`
    /// is a home directory or holds one, what is under a dot entry at the top of that home.
    pub(crate) fn hides(&self, root: &Path, path: &Path) -> bool {
        self.covers(path)
            || self.homes_in(root).any(|home| {
                let first = path.strip_prefix(home).ok().and_then(|rel| rel.components().next());
                first.is_some_and(|name| is_dot(name.as_os_str()))
                    || self.linked.iter().any(|to| !root.starts_with(to) && path.starts_with(to))
            })
    }

    /// The patterns that keep git from naming what [`Protected::hides`] below `root`.
    pub(crate) fn patterns(&self, root: &Path) -> Vec<OsString> {
        let linked = self.homes_in(root).next().map(|_| self.linked.iter()).into_iter().flatten();
        let below = self.places.iter().chain(linked).filter_map(|dir| dir.strip_prefix(root).ok());
        let mut out: Vec<OsString> = below.map(|rel| rel.as_os_str().as_bytes()).filter(|rel| !rel.is_empty()).map(anchored_dir).collect();
        for home in self.homes_in(root).filter_map(|home| home.strip_prefix(root).ok()) {
            let mut pattern = anchored(home.as_os_str().as_bytes());
            if !home.as_os_str().is_empty() {
                pattern.push("/");
            }
            pattern.push(".*");
            out.push(pattern);
        }
        out
    }
}

fn is_dot(name: &OsStr) -> bool {
    name.as_bytes().starts_with(b".")
}

fn both(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut all = Vec::with_capacity(dirs.len() * 2);
    for dir in dirs {
        all.push(dir.clone());
        if let Some(real) = resolved(dir).filter(|real| real != dir) {
            all.push(real);
        }
    }
    all
}

/// The targets of the dot entries of `home` that are links; none for a home that is not there. A
/// home that cannot be listed is an error. It reads the file system.
pub(crate) fn dot_links(home: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(home) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut links = Vec::new();
    for entry in entries {
        let entry = entry?;
        if is_dot(&entry.file_name()) && entry.file_type()?.is_symlink() {
            // One that leads nowhere, or cannot be followed, is hidden where it is written to lead.
            let path = entry.path();
            links.push(match std::fs::canonicalize(&path) {
                Ok(to) => to,
                Err(_) => home.join(std::fs::read_link(&path)?),
            });
        }
    }
    Ok(links)
}

/// `places`, each relative one taken against each of `roots`, as a program started there takes it.
pub(crate) fn placed(places: &[PathBuf], roots: &[PathBuf]) -> Vec<PathBuf> {
    let at = |place: &PathBuf| match place.is_relative() {
        true => roots.iter().map(|root| root.join(place)).collect(),
        false => vec![place.clone()],
    };
    places.iter().flat_map(at).collect()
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
    OsString::from_vec(out)
}

/// [`anchored`], for a directory only.
fn anchored_dir(path: &[u8]) -> OsString {
    let mut out = anchored(path);
    out.push("/");
    out
}

/// The patterns handed to git's `-x`, in the order of the Go host, then `below`, the directories
/// recorded on their own. The `open` directories are taken back from the deny list before the
/// configured extras.
pub(crate) fn patterns(extra: &[String], below: &[Vec<u8>], open: &HashSet<Vec<u8>>) -> Vec<OsString> {
    let dirs = DIRS.iter().map(|dir| OsString::from(format!("{dir}/")));
    let files = FILES.iter().map(OsString::from);
    let back = open.iter().filter(|dir| denied_name(last(dir))).map(|dir| {
        let mut pattern = OsString::from("!");
        pattern.push(anchored_dir(dir));
        pattern
    });
    let extra = extra.iter().map(|raw| raw.trim()).filter(|raw| !raw.is_empty()).map(OsString::from);
    dirs.chain(files).chain(back).chain(extra).chain(below.iter().map(|path| anchored_dir(path))).collect()
}
