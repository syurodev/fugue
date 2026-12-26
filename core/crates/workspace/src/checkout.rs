//! Which branch a directory is on, and whether it is in a linked worktree, read from `.git`
//! without running git. The repository is untrusted: its files are read bounded and only when
//! they are regular files, and a name that could mislead whoever reads it is not given. Every
//! call blocks on the file system.

use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use rustix::fs::{Mode, OFlags};

const MAX_GIT_FILE_BYTES: u64 = 4096;
const MAX_BRANCH_BYTES: usize = 255;
const MAX_WORKTREE_BYTES: usize = 4096;

/// Control and format characters and line separators; the two joiners of emoji and of some
/// scripts are not among them.
static HIDDEN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]--[\x{200C}\x{200D}]]").ok());

/// Where a directory sits in git. It has no `Debug`: it holds a path.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Checkout {
    /// Empty on a detached `HEAD`.
    pub branch: String,
    /// The top folder of a linked worktree; empty in a main checkout.
    pub worktree: String,
}

/// `text` when it may be shown: not empty, within `limit` and with nothing hidden in it. It is
/// never cut, since a cut name would name something else.
fn shown(text: &str, limit: usize) -> Option<String> {
    let clean = !text.is_empty() && text.len() <= limit && HIDDEN.as_ref().is_some_and(|hidden| !hidden.is_match(text));
    clean.then(|| text.to_owned())
}

/// The path without `.` and `..`, made absolute, by its text alone.
fn lexical_absolute(dir: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(dir).ok()?;
    let mut clean = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            component => clean.push(component),
        }
    }
    Some(clean)
}

/// A small regular file that is not itself a link. A pipe or a device is refused without a wait.
fn read_small(path: &Path) -> Option<String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::open(path, flags, Mode::empty()).ok()?);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_GIT_FILE_BYTES + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_GIT_FILE_BYTES).then_some(text)
}

/// The git directory a `.git` file names.
fn linked_git_dir(top: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = read_small(dot_git)?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    if target.is_empty() {
        return None;
    }
    lexical_absolute(&top.join(target))
}

/// The top folder and the git directory of the repository holding `dir`; `None` for no
/// repository and for one that cannot be read.
fn repository(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let start = lexical_absolute(dir)?;
    for top in start.ancestors() {
        let dot_git = top.join(".git");
        let git_dir = match std::fs::metadata(&dot_git) {
            Ok(found) if found.is_dir() => dot_git,
            Ok(_) => linked_git_dir(top, &dot_git)?,
            // A link that leads nowhere is a repository that cannot be read, not the lack of one.
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => match std::fs::symlink_metadata(&dot_git) {
                Ok(_) => return None,
                Err(_) => continue,
            },
            // A repository that cannot be looked at: the one around it is not the answer.
            Err(_) => return None,
        };
        return Some((top.to_owned(), git_dir));
    }
    None
}

/// The name in a `HEAD` that is on a branch.
fn branch_ref(head: &str) -> Option<&str> {
    Some(head.trim().strip_prefix("ref: refs/heads/")?.trim())
}

/// A branch name to show. No branch starts with a dot: a repository that keeps its refs in
/// tables writes `.invalid` in `HEAD`.
fn branch_name(name: &str) -> Option<String> {
    shown(name, MAX_BRANCH_BYTES).filter(|name| !name.starts_with('.'))
}

fn is_commit(head: &str) -> bool {
    matches!(head.len(), 40 | 64) && head.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `top` when its git directory is a part of another one, which is what a linked worktree has.
fn linked_worktree(top: &Path, git_dir: &Path) -> Option<String> {
    let common = read_small(&git_dir.join("commondir"))?;
    if lexical_absolute(&git_dir.join(common.trim()))? == git_dir {
        return None;
    }
    shown(std::fs::canonicalize(top).ok()?.to_str()?, MAX_WORKTREE_BYTES)
}

/// The branch and linked worktree of `dir`; both empty for no repository and for one that cannot
/// be read.
pub fn read_git_checkout(dir: &Path) -> Checkout {
    let Some((top, git_dir)) = repository(dir) else { return Checkout::default() };
    let Some(head) = read_small(&git_dir.join("HEAD")) else { return Checkout::default() };
    let branch = match branch_ref(&head) {
        Some(name) => branch_name(name).unwrap_or_default(),
        None if is_commit(head.trim()) => String::new(),
        None => return Checkout::default(),
    };
    Checkout { branch, worktree: linked_worktree(&top, &git_dir).unwrap_or_default() }
}

/// The branch of the repository holding `dir`; `None` for a detached `HEAD`, for no repository
/// and for one that cannot be read. A name that is over 255 bytes, starts with a dot or holds a
/// character that does not show is `None` too.
pub fn read_git_branch(dir: &str) -> Option<String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return None;
    }
    let (_, git_dir) = repository(Path::new(dir))?;
    branch_name(branch_ref(&read_small(&git_dir.join("HEAD"))?)?)
}
