//! Which stored items a rows request reads: whole turns, at most [`WINDOW_CAP`] of them. The port
//! of `internal/app/transcript_rows_window.go`.

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::turn_that_runs;
use fugue_vendorstore::{Reading, StoredItem};

use super::wire_rows;

const DEFAULT_LIMIT: usize = 200;
const LIMIT_MAX: usize = 500;
const CHUNK: usize = 200;
pub(super) const WINDOW_CAP: usize = 3000;

/// What the request asks for.
#[derive(Clone, Copy)]
pub(super) struct Cursor {
    pub(super) before: i64,
    pub(super) limit: usize,
    /// The window starts at the turn of this sequence.
    pub(super) from: u64,
    /// The window is the turn of this sequence.
    pub(super) turn_of: u64,
}

#[derive(Default)]
pub(super) struct Window {
    pub(super) items: Vec<StoredItem>,
    pub(super) has_more: bool,
    /// Nothing is newer than the window: the live items belong to it.
    pub(super) at_tail: bool,
    /// The window holds the turn that runs, if one does: its rows are marked (FUG-711). A turn read of it need not
    /// reach the tail, as a subagent of an older turn may have written since.
    pub(super) newest: bool,
    /// The window starts inside a turn, whose earlier items are `older`.
    pub(super) partial: bool,
    pub(super) older: Vec<StoredItem>,
    /// The newest turn of the window goes on past it.
    pub(super) open_tail: bool,
}

fn seq(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub(super) fn read_window(reads: &Reading<'_>, session: &str, cursor: Cursor) -> Result<Window, Error> {
    let (mut window, mut start) =
        if cursor.turn_of > 0 { read_turn(reads, session, cursor.turn_of)? } else { read_tail(reads, session, cursor)? };
    if window.items.is_empty() {
        return Ok(window);
    }
    if window.items.len() > WINDOW_CAP {
        window.items.drain(..window.items.len() - WINDOW_CAP);
        (start, window.has_more) = (None, true);
    }
    frame_older(reads, session, &mut window, start)?;
    if !window.at_tail && cursor.turn_of == 0 {
        if let Some(last) = window.items.last() {
            let newer = reads.transcript_after(session, last.sequence, 1)?;
            window.open_tail = newer.first().is_some_and(|item| item.turn_id == last.turn_id);
        }
    }
    Ok(window)
}

/// Whether older items exist, and the cut turn's earlier items when the window starts inside one.
fn frame_older(reads: &Reading<'_>, session: &str, window: &mut Window, start: Option<i64>) -> Result<(), Error> {
    let Some(first) = window.items.first() else { return Ok(()) };
    let (sequence, turn) = (first.sequence, first.turn_id.clone());
    if !window.has_more {
        window.has_more = !reads.transcript(session, sequence, 1)?.is_empty();
    }
    if !window.has_more {
        return Ok(());
    }
    let start = match start {
        Some(start) => start,
        None => start_of_turn(reads, session, &turn)?,
    };
    if start >= sequence {
        return Ok(());
    }
    window.older = reads.transcript_range(session, start, sequence, WINDOW_CAP)?;
    window.older.retain(|item| item.turn_id == turn);
    window.partial = true;
    Ok(())
}

/// The newest items before the cursor, grown back to the start of their oldest turn. The start
/// is returned when the window reaches it.
fn read_tail(reads: &Reading<'_>, session: &str, cursor: Cursor) -> Result<(Window, Option<i64>), Error> {
    let before = if cursor.from > 0 { 0 } else { cursor.before };
    let mut window = Window { at_tail: before == 0, newest: before == 0, ..Window::default() };
    let (pick, newest) = if cursor.from > 0 {
        let after = i64::try_from(cursor.from.min(1 << 62)).unwrap_or(1 << 62) + 1;
        (reads.transcript(session, after, 1)?.into_iter().next(), Vec::new())
    } else {
        let limit = if cursor.limit == 0 { DEFAULT_LIMIT } else { cursor.limit.min(LIMIT_MAX) };
        let newest = reads.transcript(session, before, limit)?;
        (newest.first().cloned(), newest)
    };
    let Some(pick) = pick else {
        window.items = reads.transcript_range(session, 0, before, WINDOW_CAP)?;
        window.items.extend(newest);
        return Ok((window, None));
    };
    let start = start_of_turn(reads, session, &pick.turn_id)?;
    let up_to = newest.first().map_or(before, |item| item.sequence);
    let room = WINDOW_CAP.saturating_sub(newest.len());
    if room > 0 && (up_to == 0 || start < up_to) {
        window.items = reads.transcript_range(session, start, up_to, room)?;
    }
    window.items.extend(newest);
    let whole = window.items.first().is_some_and(|item| item.sequence == start);
    Ok((window, whole.then_some(start)))
}

/// The whole turn that holds the item at `sequence`.
fn read_turn(reads: &Reading<'_>, session: &str, sequence: u64) -> Result<(Window, Option<i64>), Error> {
    let missing = || Error::new(Code::TranscriptItemNotFound, "no transcript item has this sequence");
    let cursor = i64::try_from(sequence).ok().and_then(|cursor| cursor.checked_add(1));
    let cursor = cursor.ok_or_else(|| Error::new(Code::InvalidArgument, "transcript sequence out of range"))?;
    let at = reads.transcript(session, cursor, 1)?.into_iter().next();
    let at = at.filter(|item| seq(item.sequence) == sequence).ok_or_else(missing)?;
    let turn = at.turn_id.clone();
    let start = start_of_turn(reads, session, &turn)?;
    let mut window = Window::default();
    if start < at.sequence {
        window.items = reads.transcript_range(session, start, at.sequence, WINDOW_CAP)?;
    }
    window.items.push(at);
    // Grow forward to the end of the turn.
    loop {
        let after = window.items.last().map_or(0, |item| item.sequence);
        let newer = reads.transcript_after(session, after, CHUNK)?;
        if newer.is_empty() {
            window.at_tail = true;
            break;
        }
        let total = newer.len();
        let before = window.items.len();
        window.items.extend(newer.into_iter().take_while(|item| item.turn_id == turn));
        if window.items.len() - before < total {
            break;
        }
    }
    window.newest = window.at_tail || !a_newer_turn(reads, session, &window, &turn)?;
    Ok((window, Some(start)))
}

/// Whether the lead of another turn wrote after the window. What comes late to an older turn does not end this one.
fn a_newer_turn(reads: &Reading<'_>, session: &str, window: &Window, turn: &str) -> Result<bool, Error> {
    let mut after = window.items.last().map_or(0, |item| item.sequence);
    loop {
        let newer = reads.transcript_after(session, after, CHUNK)?;
        let Some(last) = newer.last() else { return Ok(false) };
        after = last.sequence;
        let rows = newer.iter().map(|item| wire_rows::row_item(item, None, false)).collect::<Result<Vec<_>, _>>()?;
        if turn_that_runs(&rows).is_some_and(|lead| lead != turn) {
            return Ok(true);
        }
    }
}

fn start_of_turn(reads: &Reading<'_>, session: &str, turn: &str) -> Result<i64, Error> {
    let start = reads.turn_start(session, turn)?;
    start.ok_or_else(|| Error::new(Code::Internal, "a transcript turn that holds an item has no start"))
}
