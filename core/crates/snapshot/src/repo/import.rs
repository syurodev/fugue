//! Streaming many new files into `git fast-import`. Files are read on blocking threads, without
//! following links, and handed over in bounded batches.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use super::capture::Context;
use super::plan::Candidate;
use super::{Repo, IMPORT_REF};
use crate::error::{self, Result};
use crate::git::{Git, Lease};
use crate::limits::{Skip, SkipReason};
use crate::safefs::Tree;

const FILES_PER_TAKE: usize = 256;
const BATCH_BYTES: usize = 4 << 20;
const READERS: usize = 4;

pub(super) struct Import<'a> {
    pub(super) repo: &'a Repo,
    pub(super) context: &'a Context,
    pub(super) lease: &'a Lease,
    pub(super) tree: &'a Arc<Tree>,
    pub(super) cancel: &'a Arc<AtomicBool>,
}

#[derive(Default)]
struct Batch {
    data: Vec<u8>,
    skipped: Vec<Skip>,
}

struct Reader {
    tree: Arc<Tree>,
    entries: Arc<Vec<Candidate>>,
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
            let Some(take) = self.entries.get(start..self.entries.len().min(start.saturating_add(FILES_PER_TAKE))) else { break };
            if take.is_empty() {
                break;
            }
            for entry in take {
                if self.cancel.load(Ordering::Relaxed) {
                    return;
                }
                self.one(entry, &mut batch);
                // A closed channel means the import was given up.
                if batch.data.len() >= BATCH_BYTES && self.out.blocking_send(std::mem::take(&mut batch)).is_err() {
                    return;
                }
            }
        }
        let _ = self.out.blocking_send(batch);
    }

    fn one(&self, entry: &Candidate, batch: &mut Batch) {
        let read = if entry.mode == "120000" { self.tree.readlink(&entry.path) } else { self.tree.read(&entry.path, self.max) };
        let mut skip = |reason, bytes| batch.skipped.push(Skip { path: entry.path.clone(), reason, bytes });
        match read {
            Err(_) => skip(SkipReason::Unreadable, 0),
            // The file grew since it was looked at.
            Ok(data) if data.len() as u64 > self.max => skip(SkipReason::TooLarge, data.len() as u64),
            Ok(data) => record(&mut batch.data, entry.mode, &entry.path, &data),
        }
    }
}

fn record(out: &mut Vec<u8>, mode: &str, path: &[u8], data: &[u8]) {
    out.extend_from_slice(b"M ");
    out.extend_from_slice(mode.as_bytes());
    out.extend_from_slice(b" inline ");
    quoted(out, path);
    out.extend_from_slice(format!("\ndata {}\n", data.len()).as_bytes());
    out.extend_from_slice(data);
    out.push(b'\n');
}

/// A path as fast-import reads it: quoted C-style when a plain one would be misread.
pub(crate) fn quoted(out: &mut Vec<u8>, path: &[u8]) {
    if !path.starts_with(b"\"") && !path.iter().any(|b| matches!(b, b'\n' | b'\r' | b'\\')) {
        return out.extend_from_slice(path);
    }
    out.push(b'"');
    for &b in path {
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            0..0x20 | 0x7f => out.extend_from_slice(format!("\\{b:03o}").as_bytes()),
            _ => out.push(b),
        }
    }
    out.push(b'"');
}

/// Commits `entries` on top of `base` to the import ref and returns what could not be read.
pub(super) async fn fast_import(import: Import<'_>, base: Option<&str>, entries: Vec<Candidate>) -> Result<Vec<Skip>> {
    let args: Vec<&std::ffi::OsStr> = ["--force", "--quiet", "--done", "--date-format=raw"].iter().map(AsRef::as_ref).collect();
    let target = import.repo.target(import.lease);
    let command = import.context.git.command(target, &["pack.compression=0"], "fast-import", &args);
    let mut git = Git::start(command, "fast-import", true, Some(import.lease))?;
    let mut stdin = git.stdin()?;
    let mut header = format!("commit {IMPORT_REF}\ncommitter fugue <fugue@local> 0 +0000\ndata 0\n\n");
    if let Some(base) = base {
        header.push_str(&format!("M 040000 {base} \"\"\n"));
    }
    let written = |err: std::io::Error| error::io("write to git fast-import", &err);
    stdin.write_all(header.as_bytes()).await.map_err(written)?;

    let readers = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).min(READERS);
    let (out, mut batches) = mpsc::channel(readers);
    let (entries, next) = (Arc::new(entries), Arc::new(AtomicUsize::new(0)));
    let jobs: Vec<_> = (0..readers)
        .map(|_| {
            let reader = Reader {
                tree: Arc::clone(import.tree),
                entries: Arc::clone(&entries),
                next: Arc::clone(&next),
                cancel: Arc::clone(import.cancel),
                max: import.context.limits.max_file_bytes,
                out: out.clone(),
            };
            tokio::task::spawn_blocking(move || reader.run())
        })
        .collect();
    drop(out);
    let mut skipped = Vec::new();
    while let Some(batch) = batches.recv().await {
        skipped.extend(batch.skipped);
        stdin.write_all(&batch.data).await.map_err(written)?;
    }
    // A reader that did not finish leaves files out, and then nothing may be committed.
    for job in jobs {
        job.await.map_err(|_| error::internal("a reader of the project stopped"))?;
    }
    stdin.write_all(b"done\n").await.map_err(written)?;
    stdin.shutdown().await.map_err(written)?;
    drop(stdin);
    git.finish().await?;
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(skipped)
}
