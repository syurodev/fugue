//! What the environment of an adopted process says of it (FUG-655). Linux only.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use fugue_platform::children::OWN_MARK;

use crate::adopt::MARK;

/// How much of an environment is searched for a mark. One behind it is not found.
const MAX_ENVIRON: u64 = 4 << 20;

/// Whether the environment of the process whose directory is `of` says that one of this host's
/// own commands left it, and no vendor's run did: with both marks the vendor's wins.
pub(crate) fn spared(of: &Path, host: &str) -> bool {
    let (own, tree) = (format!("{OWN_MARK}={host}"), format!("{MARK}={host}"));
    let (mut owned, mut vendors) = (false, false);
    each_entry(of, |held| {
        owned |= held == own.as_bytes();
        vendors |= held.starts_with(tree.as_bytes());
    });
    owned && !vendors
}

/// Whether the environment holds `entry`, a whole `NAME=value`.
pub(crate) fn marked(of: &Path, entry: &str) -> bool {
    let mut found = false;
    each_entry(of, |held| found |= held == entry.as_bytes());
    found
}

/// Gives every `NAME=value` of the environment of the process whose directory is `of` to
/// `take`. A main thread that ended has given its memory up, and the threads that run on still
/// have it, so they are asked then.
fn each_entry(of: &Path, mut take: impl FnMut(&[u8])) {
    if entries(&of.join("environ"), &mut take) {
        return;
    }
    for task in fs::read_dir(of.join("task")).into_iter().flatten().flatten() {
        if entries(&task.path().join("environ"), &mut take) {
            return;
        }
    }
}

/// Whether the environment at `file` held anything.
fn entries(file: &Path, take: &mut impl FnMut(&[u8])) -> bool {
    let mut environ = Vec::new();
    let read = File::open(file).and_then(|file| file.take(MAX_ENVIRON).read_to_end(&mut environ));
    let held = read.is_ok() && !environ.is_empty();
    if held {
        environ.split(|byte| *byte == 0).for_each(take);
    }
    // It may hold a token: no copy is kept past the search.
    environ.fill(0);
    held
}
