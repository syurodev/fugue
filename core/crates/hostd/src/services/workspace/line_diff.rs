//! Which lines of a file differ from the text a turn started with, as `ReadLocalFile` answers it.
//! Both sides are compared line by line: a line ending, a byte order mark and the final newline
//! are no change.

use std::time::{Duration, Instant};

use fugue_proto::generated::fugue::workspace::v1 as pb;
use similar::{capture_diff_slices_deadline, Algorithm, DiffTag};

/// The most changes of one answer; a file that differs in more places is not compared.
pub(super) const MAX_CHANGES: usize = 4_000;
/// The most old text of one change and of one answer, unless one change is asked for in full.
pub(super) const CHANGE_BYTES: usize = 16 << 10;
pub(super) const ANSWER_BYTES: usize = 128 << 10;
/// The old text of the one change asked for: the largest file a baseline is kept of.
const FULL_BYTES: usize = 1 << 20;

/// `old_len` lines from `old_start` were replaced by `new_len` lines from `new_start`, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hunk {
    pub(super) old_start: usize,
    pub(super) old_len: usize,
    pub(super) new_start: usize,
    pub(super) new_len: usize,
}

/// The places where `new` differs from `old`, in order and apart; `None` when `deadline` passed first.
fn compare(old: &[&str], new: &[&str], deadline: Instant) -> Option<Vec<Hunk>> {
    let ops = capture_diff_slices_deadline(Algorithm::Myers, old, new, Some(deadline));
    // Out of time the library gives a rough answer and not none.
    if Instant::now() >= deadline {
        return None;
    }
    // Both sides are counted from the lengths: where the library has one side of an op that
    // only removes or only adds, the start of the other side can be wrong.
    let (mut old_at, mut new_at) = (0, 0);
    let (mut hunks, mut open) = (Vec::new(), None::<Hunk>);
    for op in ops {
        let (old_len, new_len) = (op.old_range().len(), op.new_range().len());
        if op.tag() != DiffTag::Equal {
            // Ops with no equal line between them are one place.
            let hunk = open.get_or_insert(Hunk { old_start: old_at, old_len: 0, new_start: new_at, new_len: 0 });
            hunk.old_len += old_len;
            hunk.new_len += new_len;
        } else if old_len > 0 {
            hunks.extend(open.take());
        }
        old_at += old_len;
        new_at += new_len;
    }
    hunks.extend(open);
    Some(hunks)
}

/// The lines of a text whose one final newline is already taken off.
fn lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

/// A baseline as the lines of a file. One with mixed line endings is kept as it was on disk,
/// its final newline included.
fn old_lines(baseline: &str) -> Vec<&str> {
    let mixed = baseline.contains("\r\n");
    lines(if mixed { baseline.strip_suffix('\n').unwrap_or(baseline) } else { baseline })
}

/// At most `cap` bytes of `text`, cut between characters, and whether anything was left.
fn cut(mut text: String, cap: usize) -> (String, bool) {
    if text.len() <= cap {
        return (text, false);
    }
    let at = (0..=cap).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    text.truncate(at);
    (text, true)
}

/// What differs, without the words about the baseline itself.
pub(super) struct Differences {
    pub(super) changes: Vec<pb::LineChange>,
    pub(super) added: i64,
    pub(super) removed: i64,
}

fn wire(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// What `current` differs in from `baseline`, both without their final newline. `full_old_line` is
/// the `old_start_line` of a change whose old text is wanted whole, or 0. `None` when it could
/// not be compared within `budget` or differs in too many places.
pub(super) fn differences(baseline: &str, current: &str, full_old_line: i64, budget: Duration) -> Option<Differences> {
    let deadline = Instant::now() + budget;
    let old = old_lines(baseline);
    let new = lines(current.strip_prefix('\u{feff}').unwrap_or(current));
    let hunks = compare(&old, &new, deadline)?;
    if hunks.len() > MAX_CHANGES {
        return None;
    }
    let mut out = Differences { changes: Vec::with_capacity(hunks.len()), added: 0, removed: 0 };
    let mut left = ANSWER_BYTES;
    for hunk in hunks {
        let kind = match (hunk.old_len, hunk.new_len) {
            (0, _) => "added",
            (_, 0) => "deleted",
            _ => "changed",
        };
        let old_start_line = wire(hunk.old_start + 1);
        let gone = old[hunk.old_start..hunk.old_start + hunk.old_len].join("\n");
        let (old_text, old_text_cut) = match old_start_line == full_old_line {
            true => cut(gone, FULL_BYTES),
            false => cut(gone, CHANGE_BYTES.min(left)),
        };
        if old_start_line != full_old_line {
            left -= old_text.len();
        }
        out.added += wire(hunk.new_len);
        out.removed += wire(hunk.old_len);
        out.changes.push(pb::LineChange {
            kind: kind.to_owned(),
            start_line: wire(hunk.new_start + 1),
            line_count: wire(hunk.new_len),
            old_start_line,
            old_line_count: wire(hunk.old_len),
            old_text,
            old_text_cut,
            ..Default::default()
        });
    }
    Some(out)
}
