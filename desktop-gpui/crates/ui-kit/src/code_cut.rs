//! What of a text a grammar is given: the middles of the long runs in its long lines are left out, and the colours are
//! put back over the whole text. Fonts and images held as base64 make a small file too large to parse (FUG-714).
//!
//! Only letters, digits, `+`, `=`, `/`, `-` and `_` are left out, so no quote, bracket, space or line end ever goes,
//! and each cut stands between two letters or digits. The first `//` and the first `--` of a run stay: each may start a
//! comment, and what follows one in the run is in it.

use std::borrow::Cow;
use std::ops::Range;

/// A line up to this is parsed whole.
const LONG_LINE: usize = 2000;
/// A run of a long line past this loses its middle.
const LONG_RUN: usize = 256;
/// What stays of each end of a run.
const END: usize = 32;

/// The text for the grammar, and where it was cut.
pub(crate) struct Cut<'a> {
    pub(crate) text: Cow<'a, str>,
    /// Each cut: where it is in `text`, and how many bytes were left out there and before.
    gaps: Vec<(usize, usize)>,
}

fn of_a_run(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'=' | b'/' | b'-' | b'_')
}

/// The parts of `run`, a run of `bytes`, that are left out: between its two ends, and around each pair that stays.
fn left_out(bytes: &[u8], run: Range<usize>, out: &mut Vec<Range<usize>>) {
    let alnum = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_alphanumeric);
    let pair = |mark: u8, from: usize, to: usize| {
        let found = bytes.get(from..to).and_then(|part| part.windows(2).position(|two| two == [mark, mark]));
        found.map(|at| from + at..from + at + 2)
    };
    let mut from = run.start + END;
    let mut to = run.end - END;
    let mut stays: Vec<Range<usize>> = [pair(b'/', from, to), pair(b'-', from, to)].into_iter().flatten().collect();
    stays.sort_by_key(|kept| kept.start);
    stays.push(to..to);
    for kept in stays {
        to = kept.start;
        while from < to && !alnum(from - 1) {
            from += 1;
        }
        while to > from && !alnum(to) {
            to -= 1;
        }
        if to > from + END {
            out.push(from..to);
        }
        from = from.max(kept.end);
    }
}

/// `text` with the middles of its long runs left out; itself when it has no long line.
pub(crate) fn cut(text: &str) -> Cut<'_> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if line.len() > LONG_LINE {
            let mut at = 0;
            for run in line.as_bytes().split(|byte| !of_a_run(*byte)) {
                if run.len() > LONG_RUN {
                    left_out(bytes, start + at..start + at + run.len(), &mut out);
                }
                at += run.len() + 1;
            }
        }
        start += line.len();
    }
    if out.is_empty() {
        return Cut { text: Cow::Borrowed(text), gaps: Vec::new() };
    }
    let mut parsed = String::with_capacity(text.len() - out.iter().map(Range::len).sum::<usize>());
    let mut gaps = Vec::with_capacity(out.len());
    let (mut from, mut gone) = (0, 0);
    for gap in out {
        // Both ends are ASCII, so these are the ends of characters.
        parsed.push_str(text.get(from..gap.start).unwrap_or_default());
        gone += gap.len();
        gaps.push((parsed.len(), gone));
        from = gap.end;
    }
    parsed.push_str(text.get(from..).unwrap_or_default());
    Cut { text: Cow::Owned(parsed), gaps }
}

impl Cut<'_> {
    pub(crate) fn into_owned(self) -> Cut<'static> {
        Cut { text: Cow::Owned(self.text.into_owned()), gaps: self.gaps }
    }

    /// Where a place of `text` is in the whole text. A place at a cut is after what was left out there.
    fn whole(&self, at: usize) -> usize {
        let before = self.gaps.partition_point(|(gap, _)| *gap <= at);
        at + before.checked_sub(1).and_then(|last| self.gaps.get(last)).map_or(0, |(_, gone)| *gone)
    }

    /// The part of `text` whose styles cover `range` of the whole text.
    pub(crate) fn part(&self, range: Range<usize>) -> Range<usize> {
        // The place in `text` of `at`, and whether `at` was left out.
        let place = |at: usize| {
            let (mut gone, mut left_out) = (0, false);
            let before = self.gaps.partition_point(|(gap, total)| gap + total <= at);
            if let Some((_, total)) = before.checked_sub(1).and_then(|last| self.gaps.get(last)) {
                gone = *total;
            }
            let mut place = at - gone;
            if let Some((gap, _)) = self.gaps.get(before).filter(|(gap, _)| place >= *gap) {
                (place, left_out) = (*gap, true);
            }
            (place, left_out)
        };
        let (start, left_out) = place(range.start);
        // A part that starts in a cut takes its colour from the byte before the cut.
        start.saturating_sub(usize::from(left_out))..place(range.end).0.min(self.text.len())
    }

    /// The styles of parts of `text` as styles of `range` of the whole text. What was left out has the style of the
    /// byte before it.
    pub(crate) fn spread<S>(&self, styles: Vec<(Range<usize>, S)>, range: Range<usize>) -> Vec<(Range<usize>, S)> {
        if self.gaps.is_empty() {
            return styles;
        }
        let held = |(part, style): (Range<usize>, S)| {
            let part = self.whole(part.start).max(range.start)..self.whole(part.end).min(range.end);
            (!part.is_empty()).then_some((part, style))
        };
        styles.into_iter().filter_map(held).collect()
    }
}

#[cfg(test)]
#[path = "code_cut_tests.rs"]
mod tests;
