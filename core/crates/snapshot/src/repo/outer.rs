//! What the user's own git knows about a work tree and the shadow repository cannot see: the ignore
//! rules from above it and the files the user's index tracks. Git is asked through a git directory
//! of our own inside the shadow, with a copy of that index. Nothing of the user's is written,
//! locked or run, and no setting of the enclosing repository is read.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};

use super::enclosing::{enclosing, small, Enclosing};
use super::Context;
use crate::error::{self, Result};
use crate::exclude::open_dirs;
use crate::git::{Lease, Target};
use crate::looks::Look;

/// The bounds of one rules file from above the work tree: over the first one the snapshot says it
/// is incomplete, over the second it is refused, as git holds the whole file in memory.
const MAX_RULES: u64 = 1 << 20;
const MAX_ABOVE: u64 = 16 << 20;
/// The bound of the user's index.
const MAX_INDEX: u64 = 256 << 20;
/// The mode of a submodule in an index.
const GITLINK: &[u8] = b"160000 ";

/// The paths, relative to the work tree, that the user's index tracks.
pub(crate) type Tracked = Arc<HashSet<Vec<u8>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexKey([u64; 7]);

/// What the user's index says of the work tree.
#[derive(Clone, Default)]
pub(crate) struct Listed {
    pub(crate) tracked: Tracked,
    /// The directories under a denied name that hold tracked files.
    pub(crate) open: Arc<HashSet<Vec<u8>>>,
    /// Not all of those could be opened.
    closed: bool,
}

/// The last listing of the user's index, kept until that file changes.
pub(crate) type IndexCache = Mutex<Option<(IndexKey, PathBuf, Listed)>>;

pub(crate) struct Outer {
    pub(crate) enclosing: Enclosing,
    pub(crate) listed: Listed,
    /// The user's index is there and could not be read, the whole tree is ignored, or a rules file
    /// from above could not be read as git reads it.
    pub(crate) incomplete: bool,
    /// Changes whenever a rule from outside the tree does.
    pub(crate) hash: [u8; 32],
    rules: PathBuf,
}

fn private_dir(path: &Path) -> Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(|err| error::io("create the rules directory", &err))
}

fn private_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let written = options.open(path).and_then(|mut file| file.write_all(data));
    written.map_err(|err| error::io("write a rules file", &err))
}

/// The bytes of a rules file from outside the tree, and whether it is an odd one: over the bound,
/// or a directory or a file nobody can read, which gives git no rules. A FIFO, a device or an
/// endless file would hold git, so it is refused.
fn rules_file(path: &Path, follow: bool) -> Result<(Vec<u8>, bool)> {
    match small(path, follow, MAX_ABOVE) {
        Ok(data) => {
            let data = data.unwrap_or_default();
            let odd = data.len() as u64 > MAX_RULES;
            Ok((data, odd))
        }
        Err(err) => {
            let meta = if follow { std::fs::metadata(path) } else { std::fs::symlink_metadata(path) };
            if err.kind() == std::io::ErrorKind::PermissionDenied || meta.is_ok_and(|meta| meta.is_dir()) {
                return Ok((Vec::new(), true));
            }
            Err(error::too_large("a file of ignore rules cannot be read"))
        }
    }
}

fn absorb(hash: &mut Sha256, data: &[u8]) {
    hash.update((data.len() as u64).to_le_bytes());
    hash.update(data);
}

/// Writes the git directory the rules are asked through, sums the rules from outside the tree and
/// says whether one of those files is odd.
fn set_up(rules: &Path, found: &Enclosing, extra: &[String], global: &Path) -> Result<([u8; 32], bool)> {
    for dir in ["objects", "refs", "info"] {
        private_dir(&rules.join(dir))?;
    }
    private_file(&rules.join("HEAD"), b"ref: refs/heads/main\n")?;
    let (mut exclude, mut odd) = match &found.common {
        Some(common) => rules_file(&common.join("info/exclude"), true)?,
        None => (Vec::new(), false),
    };
    for pattern in extra.iter().map(|raw| raw.trim()).filter(|raw| !raw.is_empty()) {
        exclude.push(b'\n');
        exclude.extend_from_slice(pattern.as_bytes());
    }
    private_file(&rules.join("info/exclude"), &exclude)?;
    let mut hash = Sha256::new();
    absorb(&mut hash, found.base.as_os_str().as_bytes());
    absorb(&mut hash, &exclude);
    // The configured global file; a missing one and /dev/null are no rules.
    let mut sum = |(data, strange): (Vec<u8>, bool)| {
        odd |= strange;
        absorb(&mut hash, &data);
    };
    sum(if global == Path::new("/dev/null") { (Vec::new(), false) } else { rules_file(global, true)? });
    let mut above = found.base.clone();
    for part in found.prefix.split(|b| *b == b'/').filter(|part| !part.is_empty()) {
        sum(rules_file(&above.join(".gitignore"), false)?);
        above.push(OsStr::from_bytes(part));
    }
    Ok((hash.finalize().into(), odd))
}

fn index_key(path: &Path) -> std::io::Result<Option<IndexKey>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let n = |value: i64| value.cast_unsigned();
    Ok(Some(IndexKey([meta.dev(), meta.ino(), meta.len(), n(meta.mtime()), n(meta.mtime_nsec()), n(meta.ctime()), n(meta.ctime_nsec())])))
}

/// Copies the index, and the shared part of a split one, into the rules directory.
fn copy_index(git_dir: &Path, rules: &Path) -> Result<()> {
    let failed = |_| error::unavailable("the index cannot be copied");
    for entry in std::fs::read_dir(rules).map_err(failed)?.filter_map(std::result::Result::ok) {
        if entry.file_name().as_bytes().starts_with(b"sharedindex.") {
            std::fs::remove_file(entry.path()).map_err(failed)?;
        }
    }
    let mut names: Vec<OsString> = vec!["index".into()];
    let shared = std::fs::read_dir(git_dir).map_err(failed)?.filter_map(std::result::Result::ok).map(|entry| entry.file_name());
    names.extend(shared.filter(|name| name.as_bytes().starts_with(b"sharedindex.")).take(4));
    for name in names {
        let data = small(&git_dir.join(&name), false, MAX_INDEX).map_err(failed)?;
        private_file(&rules.join(&name), &data.unwrap_or_default())?;
    }
    Ok(())
}

/// The entries of `ls-files --stage`, without submodules, below `prefix`.
fn entries(raw: &[u8], prefix: &[u8]) -> HashSet<Vec<u8>> {
    raw.split(|b| *b == 0)
        .filter(|record| !record.starts_with(GITLINK))
        .filter_map(|record| {
            let at = record.iter().position(|b| *b == b'\t')?;
            below(&record[at + 1..], prefix).map(<[u8]>::to_vec)
        })
        .collect()
}

fn below<'a>(path: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if prefix.is_empty() {
        return Some(path);
    }
    path.strip_prefix(prefix)?.strip_prefix(b"/")
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|_| error::internal("reading the ignore rules stopped"))?
}

/// A name no rule is written for.
const ANY_NAME: &[u8] = b"fugue-any-name";

impl Outer {
    /// Reads the rules that apply to `work_tree`. A home directory, or the file system root, that
    /// ignores the whole tree (a repository of dot files) is not taken as its repository.
    pub(crate) async fn read(context: &Context, lease: &Lease, shadow: &Path, work_tree: &Path, cache: &IndexCache) -> Result<Self> {
        let (tree, protected) = (work_tree.to_path_buf(), Arc::clone(&context.protected));
        let found = context.looks.run(Look::Read, work_tree, move || enclosing(&tree, &protected)).await?;
        let mut outer = Self::of(context, lease, shadow, work_tree, found, cache).await?;
        if outer.enclosing.prefix.is_empty() {
            return Ok(outer);
        }
        let prefix_ignored = !outer.check(context, lease, &[b"".as_slice()]).await?.is_empty();
        if prefix_ignored {
            let base = &outer.enclosing.base;
            let home = Some(base) == context.home.as_ref() || base.parent().is_none();
            if home {
                return Self::of(context, lease, shadow, work_tree, Enclosing::none(work_tree), cache).await;
            }
            // With nothing tracked in it, the directory is not part of that repository, but the
            // rules there still name what is secret: they are asked as if it were the top.
            if outer.listed.tracked.is_empty() && !outer.incomplete {
                outer.enclosing.prefix.clear();
                // Rules that ignore any name leave nothing to record, which the turn says.
                outer.incomplete = !outer.check(context, lease, &[ANY_NAME]).await?.is_empty();
                return Ok(outer);
            }
            outer.incomplete = true;
        }
        Ok(outer)
    }

    async fn of(context: &Context, lease: &Lease, shadow: &Path, work_tree: &Path, found: Enclosing, cache: &IndexCache) -> Result<Self> {
        let rules = shadow.join("rules");
        let (dir, extra, global) = (rules.clone(), context.limits.extra_excludes.clone(), context.git.excludes.clone());
        let set = move || set_up(&dir, &found, &extra, &global).map(|sum| (found, sum));
        let (found, (hash, odd)) = context.looks.run(Look::Read, work_tree, set).await??;
        let mut outer = Self { incomplete: found.unknown || odd, enclosing: found, listed: Listed::default(), hash, rules };
        match outer.list(context, lease, work_tree, cache).await {
            Ok(listed) => {
                outer.incomplete |= listed.closed;
                outer.listed = listed;
            }
            Err(err) if err.code() == fugue_platform::errcode::Code::DeadlineExceeded => return Err(err),
            Err(_) => outer.incomplete = true,
        }
        Ok(outer)
    }

    /// The files the user's index tracks below the work tree.
    async fn list(&self, context: &Context, lease: &Lease, work_tree: &Path, cache: &IndexCache) -> Result<Listed> {
        let Some(git_dir) = self.enclosing.git_dir.clone() else { return Ok(Listed::default()) };
        let index = git_dir.join("index");
        let failed = |err: std::io::Error| error::io("look at the index", &err);
        let looked = index.clone();
        let Some(key) = context.looks.run(Look::Read, work_tree, move || index_key(&looked)).await?.map_err(failed)? else {
            return Ok(Listed::default());
        };
        let held = cache.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((_, _, listed)) = held.filter(|(was, at, _)| *was == key && at == &index) {
            return Ok(listed);
        }
        let rules = self.rules.clone();
        context.looks.run(Look::Read, work_tree, move || copy_index(&git_dir, &rules)).await??;
        let prefix = &self.enclosing.prefix;
        let mut args: Vec<OsString> = ["-z", "--stage"].iter().map(Into::into).collect();
        if !prefix.is_empty() {
            let mut spec = b":(literal)".to_vec();
            spec.extend_from_slice(prefix);
            args.extend(["--".into(), OsString::from_vec(spec)]);
        }
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        let raw = context.git.output(self.target(lease), "ls-files", &args, None, usize::try_from(MAX_INDEX).unwrap_or(usize::MAX)).await?;
        let prefix = prefix.clone();
        let listed = blocking(move || {
            let tracked = entries(&raw, &prefix);
            let (open, whole) = open_dirs(&tracked);
            Ok(Listed { tracked: Arc::new(tracked), open: Arc::new(open), closed: !whole })
        })
        .await?;
        *cache.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, index, listed.clone()));
        Ok(listed)
    }

    fn target<'a>(&'a self, lease: &'a Lease) -> Target<'a> {
        Target { git_dir: &self.rules, work_tree: Some(&self.enclosing.base), lease: Some(lease) }
    }

    /// Which of `paths`, relative to the work tree, the rules of the enclosing repository ignore.
    pub(crate) async fn check(&self, context: &Context, lease: &Lease, paths: &[&[u8]]) -> Result<HashSet<Vec<u8>>> {
        if paths.is_empty() {
            return Ok(HashSet::new());
        }
        let mut root = b"./".to_vec();
        root.extend_from_slice(&self.enclosing.prefix);
        let mut input = Vec::new();
        for path in paths {
            input.extend_from_slice(&root);
            if !path.is_empty() && !self.enclosing.prefix.is_empty() {
                input.push(b'/');
            }
            input.extend_from_slice(path);
            input.push(0);
        }
        let args = ["--no-index", "-z", "--stdin"];
        let max = input.len() + 1;
        // Exit 1 says that nothing is ignored.
        let raw = context.git.query(self.target(lease), "check-ignore", &args, &input, max).await?;
        let skip = if self.enclosing.prefix.is_empty() { 0 } else { 1 };
        let records = raw.split(|b| *b == 0).filter(|record| !record.is_empty());
        Ok(records
            .filter_map(|record| record.strip_prefix(root.as_slice()))
            .map(|rest| rest.get(skip..).unwrap_or_default().to_vec())
            .collect())
    }
}
