//! Storing what was read. The bytes are read through the open directory, on blocking threads and
//! without following links, and go into `git fast-import` as blobs without names; the index then
//! takes them by their hashes. git stores nothing it read by a path of its own, which could lead
//! elsewhere by then.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::capture::Context;
use super::{remove_if_there, Repo};
use crate::error::{self, Result};
use crate::git::Lease;
use crate::limits::{Skip, SkipReason};
use crate::looks::Look;
use crate::safefs::{Entry, Tree};

const FILES_PER_TAKE: usize = 256;
const BATCH_BYTES: usize = 4 << 20;
const READERS: usize = 4;
/// Where fast-import says which hash each blob got.
const MARKS_FILE: &str = "fugue-marks";

pub(super) struct Import<'a> {
    pub(super) repo: &'a Repo,
    pub(super) context: &'a Context,
    pub(super) lease: &'a Lease,
    pub(super) tree: &'a Arc<Tree>,
    pub(super) cancel: &'a Arc<AtomicBool>,
}

/// What the index is told.
pub(super) struct Stored {
    /// `mode hash\tpath`, each ended by a NUL, as `update-index --index-info` reads them.
    pub(super) info: Vec<u8>,
    /// The paths that leave the index: no file any more, or over the size limit.
    pub(super) gone: Vec<Vec<u8>>,
    pub(super) skipped: Vec<Skip>,
}

#[derive(Default)]
struct Batch {
    data: Vec<u8>,
    /// Each blob of `data`: the number of its path and its git mode.
    blobs: Vec<(usize, &'static str)>,
    gone: Vec<Vec<u8>>,
    skipped: Vec<Skip>,
}

struct Reader {
    tree: Arc<Tree>,
    paths: Arc<Vec<Vec<u8>>>,
    next: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    max: u64,
    out: mpsc::Sender<Batch>,
}

impl Reader {
    fn run(self) {
        let mut batch = Batch::default();
        loop {
            let start = self.next.fetch_add(FILES_PER_TAKE, Ordering::Relaxed);
            let Some(take) = self.paths.get(start..self.paths.len().min(start.saturating_add(FILES_PER_TAKE))) else { break };
            if take.is_empty() {
                break;
            }
            for (at, path) in (start..).zip(take) {
                if self.cancel.load(Ordering::Relaxed) {
                    return;
                }
                self.one(at, path, &mut batch);
                // A closed channel means the import was given up.
                if batch.data.len() >= BATCH_BYTES && self.out.blocking_send(std::mem::take(&mut batch)).is_err() {
                    return;
                }
            }
        }
        let _ = self.out.blocking_send(batch);
    }

    fn one(&self, at: usize, path: &[u8], batch: &mut Batch) {
        let mut skip = |reason, bytes| batch.skipped.push(Skip { path: path.to_vec(), reason, bytes });
        let (mode, read) = match self.tree.lookup(path) {
            Entry::Regular { exec, .. } => (if exec { "100755" } else { "100644" }, self.tree.read(path, self.max)),
            Entry::Symlink => ("120000", self.tree.readlink(path)),
            // The old entry stays: a file that cannot be read is not a deleted one.
            Entry::Unreadable => return skip(SkipReason::Unreadable, 0),
            found => {
                // What is in a directory that took its place was not looked at.
                if found == Entry::Dir {
                    skip(SkipReason::Unreadable, 0);
                }
                return batch.gone.push(path.to_vec());
            }
        };
        match read {
            Err(_) => skip(SkipReason::Unreadable, 0),
            // The file grew since it was looked at.
            Ok(data) if data.len() as u64 > self.max => {
                skip(SkipReason::TooLarge, data.len() as u64);
                batch.gone.push(path.to_vec());
            }
            Ok(data) => {
                batch.data.extend_from_slice(format!("blob\nmark :{}\ndata {}\n", at + 1, data.len()).as_bytes());
                batch.data.extend_from_slice(&data);
                batch.data.push(b'\n');
                batch.blobs.push((at, mode));
            }
        }
    }
}

/// The index lines of `blobs`, with the hashes the marks file names.
fn info(marks: &Path, paths: &[Vec<u8>], blobs: &[(usize, &str)]) -> Result<Vec<u8>> {
    let raw = std::fs::read_to_string(marks).map_err(|err| error::io("read the hashes of the files", &err))?;
    let hashes: HashMap<usize, &str> = raw
        .lines()
        .filter_map(|line| line.strip_prefix(':')?.split_once(' '))
        .filter_map(|(mark, hash)| Some((mark.parse().ok()?, hash)))
        .collect();
    let mut out = Vec::new();
    for &(at, mode) in blobs {
        let (Some(hash), Some(path)) = (hashes.get(&(at + 1)), paths.get(at)) else {
            return Err(error::internal("git returned no hash for a file"));
        };
        out.extend_from_slice(format!("{mode} {hash}\t").as_bytes());
        out.extend_from_slice(path);
        out.push(0);
    }
    Ok(out)
}

/// Stores the files at `paths` as objects and returns what the index is to be told of them.
pub(super) async fn store(import: Import<'_>, paths: Vec<Vec<u8>>) -> Result<Stored> {
    let marks = import.repo.git_dir.join(MARKS_FILE);
    let mut export = OsString::from("--export-marks=");
    export.push(&marks);
    let args = ["--quiet".as_ref(), "--done".as_ref(), export.as_os_str()];
    let target = import.repo.target(import.lease);
    let command = import.context.git.command(target, &["pack.compression=0"], "fast-import", &args);
    let mut git = import.context.git.start(command, "fast-import", true, Some(import.lease))?;
    let mut stdin = git.stdin()?;
    let written = |err: std::io::Error| error::io("write to git fast-import", &err);

    // One hold for all readers: it is free again when the last of them ended.
    let hold = Arc::new(import.context.looks.hold(Look::Read, &import.repo.work_tree).await?);
    let readers = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(READERS);
    let (out, mut batches) = mpsc::channel(readers);
    let (paths, next) = (Arc::new(paths), Arc::new(AtomicUsize::new(0)));
    let jobs: Vec<_> = (0..readers)
        .map(|_| {
            let reader = Reader {
                tree: Arc::clone(import.tree),
                paths: Arc::clone(&paths),
                next: Arc::clone(&next),
                cancel: Arc::clone(import.cancel),
                max: import.context.limits.max_file_bytes,
                out: out.clone(),
            };
            let hold = Arc::clone(&hold);
            tokio::task::spawn_blocking(move || {
                let _hold = hold;
                reader.run();
            })
        })
        .collect();
    drop((out, hold));
    let mut all = Batch::default();
    while let Some(batch) = batches.recv().await {
        all.blobs.extend(batch.blobs);
        all.gone.extend(batch.gone);
        all.skipped.extend(batch.skipped);
        stdin.write_all(&batch.data).await.map_err(written)?;
    }
    // A reader that did not finish leaves files out, and then nothing may be taken.
    for job in jobs {
        job.await.map_err(|_| error::internal("a reader of the project stopped"))?;
    }
    stdin.write_all(b"done\n").await.map_err(written)?;
    stdin.shutdown().await.map_err(written)?;
    drop(stdin);
    git.finish().await?;
    let Batch { mut blobs, gone, mut skipped, .. } = all;
    blobs.sort_unstable();
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    let read = tokio::task::spawn_blocking(move || {
        let lines = info(&marks, &paths, &blobs);
        remove_if_there(&marks).and(lines)
    });
    let info = read.await.map_err(|_| error::internal("the scan of the project stopped"))??;
    Ok(Stored { info, gone, skipped })
}
