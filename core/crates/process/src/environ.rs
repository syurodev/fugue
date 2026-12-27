//! What the environment of an adopted process says of it (FUG-655). Linux only.
//!
//! A process that is starting a program has its new memory before its environment is in it, and
//! reads as empty: that says nothing of a mark (FUG-680). So a mark is only said to be missing
//! from an environment that was read whole, of a program that is loaded.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use fugue_platform::children::OWN_MARK;
use rustix::io::Errno;

use crate::adopt::MARK;

/// How much of an environment is searched for a mark. One behind it is not found.
const MAX_ENVIRON: u64 = 4 << 20;

/// An answer about one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Says {
    Yes,
    No,
    /// Its environment could not be read whole this time: ask again.
    NotYet,
}

/// How much of an environment reads got, the least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Got {
    /// The system refuses it, as of a process that made itself undumpable, or the process is
    /// gone: no later read tells more.
    Refused,
    /// Less than the process has.
    Part,
    Whole,
}

/// Whether the environment of the process whose directory is `of` says that one of this host's
/// own commands left it, and no vendor's run did: with both marks the vendor's wins.
pub(crate) fn spared(of: &Path, host: &str) -> Says {
    let (own, tree) = (format!("{OWN_MARK}={host}"), format!("{MARK}={host}"));
    let (mut owned, mut vendors) = (false, false);
    let got = each_entry(of, |held| {
        owned |= held == own.as_bytes();
        vendors |= held.starts_with(tree.as_bytes());
    });
    match got {
        _ if vendors => Says::No,
        Got::Whole if owned => Says::Yes,
        Got::Part => Says::NotYet,
        Got::Whole | Got::Refused => Says::No,
    }
}

/// Whether the environment holds `entry`, a whole `NAME=value`.
pub(crate) fn marked(of: &Path, entry: &str) -> Says {
    let mut found = false;
    let got = each_entry(of, |held| found |= held == entry.as_bytes());
    match got {
        _ if found => Says::Yes,
        Got::Part => Says::NotYet,
        Got::Whole | Got::Refused => Says::No,
    }
}

/// Gives every `NAME=value` of the environment of the process whose directory is `of` to
/// `take`, none that a read cut off. A main thread that ended has given its memory up, and the
/// threads that run on still have it, so they are asked then.
fn each_entry(of: &Path, mut take: impl FnMut(&[u8])) -> Got {
    let mut got = entries(of, &mut take);
    if got == Got::Whole {
        return got;
    }
    for task in fs::read_dir(of.join("task")).into_iter().flatten().flatten() {
        got = got.max(entries(&task.path(), &mut take));
        if got == Got::Whole {
            break;
        }
    }
    got
}

/// One read of the environment of the process or thread whose directory is `of`.
fn entries(of: &Path, take: &mut impl FnMut(&[u8])) -> Got {
    let mut environ = Vec::new();
    let read = File::open(of.join("environ")).and_then(|file| file.take(MAX_ENVIRON).read_to_end(&mut environ));
    // The length is asked after the read: a process that started another program meanwhile has
    // none yet, or the new one's.
    let length = length(of);
    // Not "at least": what was read of a longer one, cut off by the start of a program that has
    // a shorter one, is no whole environment.
    let read_all_of = |most: u64| matches!((&read, length), (Ok(read), Some(length)) if *read as u64 == length.min(most));
    let got = match &read {
        _ if read_all_of(MAX_ENVIRON) => Got::Whole,
        Err(err) if refused(err) => Got::Refused,
        Ok(_) | Err(_) => Got::Part,
    };
    // Short of all of it, what stands behind the last NUL may be the start of an entry, which can
    // read as another mark.
    let ended = if read_all_of(u64::MAX) { environ.len() } else { environ.iter().rposition(|byte| *byte == 0).map_or(0, |last| last + 1) };
    environ[..ended].split(|byte| *byte == 0).for_each(take);
    // It may hold a token: no copy is kept past the search.
    environ.fill(0);
    got
}

fn refused(err: &io::Error) -> bool {
    matches!(err.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied)
        || err.raw_os_error() == Some(Errno::SRCH.raw_os_error())
}

/// How long the environment of a loaded program is, by the `stat` line. `None` while one is
/// being loaded. The start and end of the environment do not tell: for a moment they are the
/// same, as of one that holds nothing. Where the code starts and ends is written after them.
fn length(of: &Path) -> Option<u64> {
    let line = fs::read(of.join("stat")).ok()?;
    let line = String::from_utf8_lossy(&line);
    // The command name, in parentheses, may hold anything. What is behind it starts with the third
    // field: the end of the code is the 27th, the start and end of the environment the 50th and
    // 51st.
    let fields: Vec<&str> = line.get(line.rfind(')')? + 1..)?.split_ascii_whitespace().collect();
    let field = |number: usize| fields.get(number - 3)?.parse::<u64>().ok();
    field(51)?.checked_sub(field(50)?).filter(|_| field(27) != Some(0))
}
