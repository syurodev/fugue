//! What goes to the child that reads a file and what comes back. The child parses another party's text with C code, so
//! the app takes its answer as untrusted: every length, place and name is looked at before it is used.

use std::time::Duration;

use gpui_base::input::FoldRange;

use crate::code_bounds::Plain;
use crate::code_spans::{Run, Spans};

/// The longest name of a capture, and the most names of one answer.
const MAX_NAME: usize = 64;
const MAX_NAMES: usize = 4096;
const RUN_BYTES: usize = 10;
const FOLD_BYTES: usize = 8;

/// What the child read of a text.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) spans: Spans,
    pub(crate) folds: Vec<FoldRange>,
}

pub(crate) fn request(grammar: &str, budget: Duration, text: &str) -> Vec<u8> {
    let grammar = &grammar.as_bytes()[..grammar.len().min(MAX_NAME)];
    let mut bytes = Vec::with_capacity(text.len() + grammar.len() + 5);
    bytes.push(grammar.len() as u8);
    bytes.extend_from_slice(grammar);
    bytes.extend_from_slice(&u32::try_from(budget.as_millis()).unwrap_or(u32::MAX).to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

/// The grammar, the time it has and the text.
pub(crate) fn read_request(bytes: &[u8]) -> Option<(&str, Duration, &str)> {
    let mut from = bytes;
    let grammar = take_text(&mut from)?;
    let budget = Duration::from_millis(u64::from(take_u32(&mut from)?));
    Some((grammar, budget, std::str::from_utf8(from).ok()?))
}

pub(crate) fn answer(read: &Result<Parsed, Plain>) -> Vec<u8> {
    let parsed = match read {
        Ok(parsed) => parsed,
        Err(plain) => return vec![plain.code()],
    };
    let (runs, names) = parsed.spans.parts();
    let mut bytes = vec![0];
    bytes.extend_from_slice(&(names.len() as u32).to_le_bytes());
    for name in names {
        let name = &name.as_bytes()[..name.len().min(MAX_NAME)];
        bytes.push(name.len() as u8);
        bytes.extend_from_slice(name);
    }
    bytes.extend_from_slice(&(runs.len() as u32).to_le_bytes());
    for run in runs {
        bytes.extend_from_slice(&run.start.to_le_bytes());
        bytes.extend_from_slice(&run.end.to_le_bytes());
        bytes.extend_from_slice(&run.name.to_le_bytes());
    }
    bytes.extend_from_slice(&(parsed.folds.len() as u32).to_le_bytes());
    for fold in &parsed.folds {
        bytes.extend_from_slice(&(fold.start_line as u32).to_le_bytes());
        bytes.extend_from_slice(&(fold.end_line as u32).to_le_bytes());
    }
    bytes
}

/// The answer about `text`; none for one that cannot be right.
pub(crate) fn read_answer(bytes: &[u8], text: &str) -> Option<Result<Parsed, Plain>> {
    let mut from = bytes;
    let code = take::<1>(&mut from)?[0];
    if code != 0 {
        let plain = Plain::of_code(code)?;
        return from.is_empty().then_some(Err(plain));
    }
    let count = take_count(&mut from, 1, MAX_NAMES)?;
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        let name = take_text(&mut from)?;
        if name.len() > MAX_NAME || !name.bytes().all(|byte| byte.is_ascii_graphic()) {
            return None;
        }
        names.push(name.to_owned().into());
    }
    let count = take_count(&mut from, RUN_BYTES, text.len())?;
    let mut runs = Vec::with_capacity(count);
    let mut after = 0;
    for _ in 0..count {
        let (start, end) = (take_u32(&mut from)?, take_u32(&mut from)?);
        let name = u16::from_le_bytes(take(&mut from)?);
        let (from_byte, to_byte) = (start as usize, end as usize);
        // In order, none over another, within the text and on the ends of characters.
        let placed = start >= after && start < end && text.is_char_boundary(from_byte) && text.is_char_boundary(to_byte);
        if !placed || usize::from(name) >= names.len() {
            return None;
        }
        after = end;
        runs.push(Run { start, end, name });
    }
    let lines = text.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let count = take_count(&mut from, FOLD_BYTES, lines)?;
    let mut folds = Vec::with_capacity(count);
    let mut next = 0;
    for _ in 0..count {
        let (start, end) = (take_u32(&mut from)? as usize, take_u32(&mut from)? as usize);
        // One a start line, in order; a fold may end after the last line.
        if start < next || end < start || end > lines {
            return None;
        }
        next = start + 1;
        folds.push(FoldRange::new(start, end));
    }
    from.is_empty().then(|| Ok(Parsed { spans: Spans::of(runs, names), folds }))
}

fn take<const N: usize>(from: &mut &[u8]) -> Option<[u8; N]> {
    let (taken, rest) = from.split_first_chunk::<N>()?;
    *from = rest;
    Some(*taken)
}

fn take_u32(from: &mut &[u8]) -> Option<u32> {
    take(from).map(u32::from_le_bytes)
}

/// A count of things of `each` bytes or more: no more than `most`, nor than what is left can hold.
fn take_count(from: &mut &[u8], each: usize, most: usize) -> Option<usize> {
    let count = take_u32(from)? as usize;
    (count <= most && count <= from.len() / each).then_some(count)
}

/// A text of a byte of length and so many bytes.
fn take_text<'a>(from: &mut &'a [u8]) -> Option<&'a str> {
    let length = usize::from(take::<1>(from)?[0]);
    let (text, rest) = from.split_at_checked(length)?;
    *from = rest;
    std::str::from_utf8(text).ok()
}

#[cfg(test)]
#[path = "code_wire_tests.rs"]
mod tests;
