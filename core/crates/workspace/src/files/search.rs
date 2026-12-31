//! Quick open: the file list of each root, kept in memory for a while, ranked against a query.
//! Nothing runs while the host is idle. The host calls [`FileIndex::invalidate`] when a watched
//! directory changes; without that a list is rebuilt after 30 s.

use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rustix::fs::FileType;

use super::ignore::Stack;
use crate::fsys::{self, Identity};
use crate::service::{Workspace, Workspaces};
use crate::Result;

const MAX_FILES: usize = 50_000;
/// Directories and files looked at in one walk, ignored ones included.
const MAX_ENTRIES: usize = 500_000;
const MAX_LISTS: usize = 8;
const MAX_DEPTH: usize = 64;
const TTL: Duration = Duration::from_secs(30);
const IDLE_TTL: Duration = Duration::from_secs(600);
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
const QUERY_MAX: usize = 256;

#[derive(Clone, PartialEq, Eq)]
pub struct FileMatch {
    pub root_name: String,
    pub path: String,
}

#[derive(Default)]
pub struct FindResult {
    pub matches: Vec<FileMatch>,
    /// A root has more files than are kept.
    pub truncated: bool,
}

/// Names and paths are the user's: not shown.
impl std::fmt::Debug for FileMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileMatch").finish_non_exhaustive()
    }
}

/// Names and paths are the user's: not shown.
impl std::fmt::Debug for FindResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindResult").field("matches", &self.matches.len()).field("truncated", &self.truncated).finish()
    }
}

struct List {
    files: Vec<String>,
    truncated: bool,
}

struct Entry {
    list: Arc<List>,
    built: SystemTime,
    used: SystemTime,
}

/// The lists, by root directory and `files.exclude`. The lock is never held while the file system
/// is read, so [`FileIndex::invalidate`] and [`FileIndex::clear`] never wait for a walk.
#[derive(Default)]
pub struct FileIndex {
    entries: Mutex<HashMap<(String, Vec<String>), Entry>>,
    /// Counts the drops, so that a list built while one was made is not kept.
    dropped: AtomicU64,
    /// Lower only in tests.
    max_files: Option<usize>,
    max_entries: Option<usize>,
    /// Run with the root between a walk and the keeping of its list.
    #[cfg(test)]
    walked: Option<fn(&FileIndex, &str)>,
}

impl FileIndex {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn with_max_files(max: usize) -> Self {
        Self { max_files: Some(max), ..Self::default() }
    }

    #[cfg(test)]
    pub(crate) fn with_max_entries(max: usize) -> Self {
        Self { max_entries: Some(max), ..Self::default() }
    }

    #[cfg(test)]
    pub(crate) fn with_walked(walked: fn(&Self, &str)) -> Self {
        Self { walked: Some(walked), ..Self::default() }
    }

    /// Drops the lists of the roots that hold `dir`.
    pub fn invalidate(&self, dir: &std::path::Path) {
        let mut entries = self.entries();
        self.dropped.fetch_add(1, Ordering::Relaxed);
        entries.retain(|(root, _), _| !dir.starts_with(root));
    }

    /// Drops every list, after a lost notification.
    pub fn clear(&self) {
        let mut entries = self.entries();
        self.dropped.fetch_add(1, Ordering::Relaxed);
        entries.clear();
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<(String, Vec<String>), Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The files of every root of the workspace ranked against `query`; an empty query lists the
    /// shallowest paths first.
    pub fn find(&self, service: &Workspaces, workspace: &Workspace, query: &str, limit: usize) -> Result<FindResult> {
        self.find_until(service, workspace, query, limit, &AtomicBool::new(false))
    }

    /// [`FileIndex::find`] that gives up once `stop` is set, when nobody waits for the answer.
    /// What it returns then is empty.
    pub fn find_until(
        &self,
        service: &Workspaces,
        workspace: &Workspace,
        query: &str,
        limit: usize,
        stop: &AtomicBool,
    ) -> Result<FindResult> {
        let limit = match limit.min(MAX_LIMIT) {
            0 => DEFAULT_LIMIT,
            limit => limit,
        };
        let mut end = query.len().min(QUERY_MAX);
        while !query.is_char_boundary(end) {
            end -= 1;
        }
        let tokens = query_tokens(&query[..end]);
        let mut out = FindResult::default();
        let mut found: Vec<(i64, usize, usize, Arc<List>, usize)> = Vec::new();
        for (at, root) in workspace.roots.iter().enumerate() {
            if workspace.invalid_roots.contains_key(&root.name) || crate::root::is_missing(root) {
                continue;
            }
            let Some(list) = self.list(service, &root.path, &workspace.config.files_exclude, stop) else {
                return Ok(FindResult::default());
            };
            out.truncated |= list.truncated;
            for (file, path) in list.files.iter().enumerate() {
                if let Some(score) = score_path(path, &tokens) {
                    found.push((score, path.len(), at, Arc::clone(&list), file));
                }
            }
        }
        // Also when every list was cached and no walk saw the flag.
        if stop.load(Ordering::Relaxed) {
            return Ok(FindResult::default());
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)).then_with(|| a.3.files[a.4].cmp(&b.3.files[b.4])));
        out.matches = found
            .iter()
            .take(limit)
            .map(|(_, _, root, list, file)| FileMatch { root_name: workspace.roots[*root].name.clone(), path: list.files[*file].clone() })
            .collect();
        Ok(out)
    }

    /// The files of every root whose path ends with `name` on whole parts, and whether a list was cut.
    pub(super) fn ending_in(&self, service: &Workspaces, workspace: &Workspace, name: &str, stop: &AtomicBool) -> (Vec<FileMatch>, bool) {
        let (mut found, mut truncated) = (Vec::new(), false);
        for root in &workspace.roots {
            if workspace.invalid_roots.contains_key(&root.name) || crate::root::is_missing(root) {
                continue;
            }
            let Some(list) = self.list(service, &root.path, &workspace.config.files_exclude, stop) else { return (Vec::new(), true) };
            truncated |= list.truncated;
            let matching = list.files.iter().filter(|path| super::rank::ends_with_parts(path, name));
            found.extend(matching.map(|path| FileMatch { root_name: root.name.clone(), path: path.clone() }));
        }
        (found, truncated)
    }

    /// The lists held now.
    pub fn held(&self) -> usize {
        self.entries().len()
    }

    /// `None` when the walk was stopped.
    fn list(&self, service: &Workspaces, root: &str, exclude: &[String], stop: &AtomicBool) -> Option<Arc<List>> {
        let key = (root.to_owned(), exclude.to_vec());
        let now = service.clock.now();
        let age = |since: SystemTime| now.duration_since(since).unwrap_or_default();
        let dropped = {
            let mut entries = self.entries();
            entries.retain(|_, entry| age(entry.used) < IDLE_TTL);
            if let Some(entry) = entries.get_mut(&key).filter(|entry| age(entry.built) < TTL) {
                entry.used = now;
                return Some(Arc::clone(&entry.list));
            }
            self.dropped.load(Ordering::Relaxed)
        };
        let list = Arc::new(self.build(service, root, exclude, stop)?);
        #[cfg(test)]
        if let Some(walked) = self.walked {
            walked(self, root);
        }
        let mut entries = self.entries();
        // A directory may have changed while it was walked.
        if self.dropped.load(Ordering::Relaxed) == dropped {
            entries.insert(key, Entry { list: Arc::clone(&list), built: now, used: now });
        }
        while entries.len() > MAX_LISTS {
            let oldest = entries.iter().min_by_key(|(key, entry)| (entry.used, (*key).clone())).map(|(key, _)| key.clone());
            match oldest {
                Some(key) => drop(entries.remove(&key)),
                None => break,
            }
        }
        Some(list)
    }

    fn build(&self, service: &Workspaces, root: &str, exclude: &[String], stop: &AtomicBool) -> Option<List> {
        let mut walk = Walker {
            stop,
            list: List { files: Vec::new(), truncated: false },
            max_files: self.max_files.unwrap_or(MAX_FILES),
            max_entries: self.max_entries.unwrap_or(MAX_ENTRIES),
            seen: 0,
            unreadable: service.unreadable_dirs(),
        };
        let listable = fsys::open_canonical_dir(root.as_ref())
            .ok()
            // A root may itself be below one of them.
            .filter(|chain| chain.iter().all(|dir| fsys::identity_of(dir.as_fd()).is_ok_and(|id| !walk.unreadable.contains(&id))))
            .and_then(|mut chain| chain.pop())
            .and_then(|dir| fsys::open_dir_at(dir.as_fd(), ".".as_ref()).ok());
        if let Some(dir) = listable {
            walk.dir(dir.as_fd(), "", &Stack::new(exclude).with_dir(dir.as_fd(), ""), 0);
        }
        (!stop.load(Ordering::Relaxed)).then_some(walk.list)
    }
}

struct Walker<'a> {
    stop: &'a AtomicBool,
    list: List,
    max_files: usize,
    max_entries: usize,
    seen: usize,
    unreadable: Vec<Identity>,
}

impl Walker<'_> {
    /// Depth first in name order. A symlink is neither followed nor listed.
    fn dir(&mut self, dir: BorrowedFd<'_>, relative: &str, stack: &Stack, depth: usize) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        if depth > MAX_DEPTH {
            self.list.truncated = true;
            return;
        }
        let mut names = Vec::new();
        let listed = fsys::each_name(dir, |name| {
            self.seen += 1;
            if let Ok(name) = name.into_string() {
                names.push(name);
            }
            self.seen < self.max_entries
        });
        self.list.truncated |= self.seen >= self.max_entries;
        if listed.is_err() {
            return;
        }
        names.sort_unstable();
        for name in names {
            if self.list.files.len() >= self.max_files && self.list.truncated {
                return;
            }
            let child = match relative {
                "" => name.clone(),
                relative => format!("{relative}/{name}"),
            };
            let Ok(stat) = fsys::stat_at(dir, name.as_ref()) else {
                continue;
            };
            match fsys::kind_of(&stat) {
                FileType::Directory if self.seen < self.max_entries && !stack.ignored(&child, true) => {
                    // Refused before anything of it is read, its `.gitignore` included.
                    let readable = |next: &OwnedFd| fsys::identity_of(next.as_fd()).map_or(true, |id| !self.unreadable.contains(&id));
                    if let Some(next) = fsys::open_dir_at(dir, name.as_ref()).ok().filter(readable) {
                        let stack = stack.with_dir(next.as_fd(), &child);
                        self.dir(next.as_fd(), &child, &stack, depth + 1);
                    }
                }
                FileType::RegularFile if !stack.ignored(&child, false) => {
                    if self.list.files.len() >= self.max_files {
                        self.list.truncated = true;
                        return;
                    }
                    self.list.files.push(child);
                }
                _ => {}
            }
        }
    }
}

/// The lowercase words of a query, at most 8 of at most 64 characters.
pub(crate) fn query_tokens(query: &str) -> Vec<Vec<char>> {
    query.split_whitespace().take(8).map(|word| word.chars().map(lower).take(64).collect()).collect()
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_subsequence(text: &str, word: &[char]) -> bool {
    let mut next = 0;
    for c in text.chars() {
        if word.get(next) == Some(&c) {
            next += 1;
        }
    }
    next == word.len()
}

/// Matches `word` greedily in `text`; characters at or after `base` are in the file name.
fn match_chars(text: &str, base: usize, before: Option<char>, word: &[char]) -> Option<i64> {
    let (mut score, mut next, mut end, mut previous) = (0, 0, usize::MAX, before);
    for (i, c) in text.char_indices() {
        if word.get(next) == Some(&lower(c)) {
            score += 1;
            if end == i {
                score += 5;
            }
            let boundary = match previous {
                None => i == 0,
                Some(p) => matches!(p, '/' | '.' | '_' | '-' | ' ') || (c.is_uppercase() && p.is_lowercase()),
            };
            if boundary {
                score += 4;
            }
            if i >= base {
                score += 3;
            }
            next += 1;
            end = i + c.len_utf8();
        }
        previous = Some(c);
    }
    (next == word.len()).then_some(score)
}

fn bonus(name: &str, word: &[char]) -> i64 {
    let word: String = word.iter().collect();
    let stem = match name.rfind('.') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    };
    if name == word || stem == word {
        60
    } else if name.starts_with(&word) {
        30
    } else if name.contains(&word) {
        40
    } else {
        25
    }
}

/// The score of a path, `None` when a word does not match.
pub(crate) fn score_path(path: &str, words: &[Vec<char>]) -> Option<i64> {
    if words.is_empty() {
        return Some(-(path.matches('/').count() as i64));
    }
    let base = path.rfind('/').map_or(0, |at| at + 1);
    let name: String = path[base..].chars().map(lower).collect();
    words.iter().try_fold(0, |total, word| {
        let score = match is_subsequence(&name, word) {
            // In the file name alone: from the start of the path the letters would come from the
            // directories.
            true => match_chars(&path[base..], 0, (base > 0).then_some('/'), word).unwrap_or(0) + bonus(&name, word),
            false => match_chars(path, base, None, word)?,
        };
        Some(total + score)
    })
}
