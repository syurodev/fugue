//! The branch a directory's repository is on, read from `.git` without running git. The
//! repository is untrusted: the files are read bounded and only when they are regular files.

use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Mode, OFlags};

const MAX_GIT_FILE_BYTES: u64 = 4096;

/// The path without `.` and `..`, made absolute, by its text alone.
fn lexical_absolute(dir: &str) -> Option<PathBuf> {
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

/// The `HEAD` of the repository a `.git` file names.
fn linked_head(repository: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = read_small(dot_git)?;
    let target = text.trim().strip_prefix("gitdir:")?.trim();
    if target.is_empty() {
        return None;
    }
    let target = repository.join(target);
    Some(lexical_absolute(target.to_str()?)?.join("HEAD"))
}

/// The branch of the repository holding `dir`; `None` for a detached `HEAD`, for no repository
/// and for one that cannot be read. It blocks on the file system.
pub fn read_git_branch(dir: &str) -> Option<String> {
    let dir = dir.trim();
    if dir.is_empty() {
        return None;
    }
    let start = lexical_absolute(dir)?;
    for repository in start.ancestors() {
        let dot_git = repository.join(".git");
        let head = match std::fs::metadata(&dot_git) {
            Ok(found) if found.is_dir() => dot_git.join("HEAD"),
            Ok(_) => linked_head(repository, &dot_git)?,
            // A link that leads nowhere is a repository that cannot be read, not the lack of one.
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => match std::fs::symlink_metadata(&dot_git) {
                Ok(_) => return None,
                Err(_) => continue,
            },
            // A repository that cannot be looked at: the one around it is not the answer.
            Err(_) => return None,
        };
        let text = read_small(&head)?;
        let branch = text.trim().strip_prefix("ref: refs/heads/")?.trim();
        return (!branch.is_empty()).then(|| branch.to_owned());
    }
    None
}
