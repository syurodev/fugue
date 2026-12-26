//! Which stored items a rows request reads: whole turns, at most [`WINDOW_CAP`] of them. The port
//! of `internal/app/transcript_rows_window.go`.

use fugue_platform::errcode::{Code, Error};
use fugue_vendorstore::StoredItem;

use super::Transcripts;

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
    /// The window starts inside a turn, whose earlier items are `older`.
    pub(super) partial: bool,
    pub(super) older: Vec<StoredItem>,
    /// The newest turn of the window goes on past it.
    pub(super) open_tail: bool,
}

fn seq(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

impl Transcripts {
    pub(super) async fn read_window(&self, session: &str, cursor: Cursor) -> Result<Window, Error> {
        let (mut window, mut start) =
            if cursor.turn_of > 0 { self.read_turn(session, cursor.turn_of).await? } else { self.read_tail(session, cursor).await? };
        if window.items.is_empty() {
            return Ok(window);
        }
        if window.items.len() > WINDOW_CAP {
            window.items.drain(..window.items.len() - WINDOW_CAP);
            (start, window.has_more) = (None, true);
        }
        self.frame_older(session, &mut window, start).await?;
        if !window.at_tail && cursor.turn_of == 0 {
            if let Some(last) = window.items.last() {
                let newer = self.store.transcript_after(session, last.sequence, 1).await?;
                window.open_tail = newer.first().is_some_and(|item| item.turn_id == last.turn_id);
            }
        }
        Ok(window)
    }

    /// Whether older items exist, and the cut turn's earlier items when the window starts inside one.
    async fn frame_older(&self, session: &str, window: &mut Window, start: Option<i64>) -> Result<(), Error> {
        let Some(first) = window.items.first() else { return Ok(()) };
        let (sequence, turn) = (first.sequence, first.turn_id.clone());
        if !window.has_more {
            window.has_more = !self.store.transcript(session, sequence, 1).await?.is_empty();
        }
        if !window.has_more {
            return Ok(());
        }
        let start = match start {
            Some(start) => start,
            None => self.start_of_turn(session, &turn).await?,
        };
        if start >= sequence {
            return Ok(());
        }
        window.older = self.store.transcript_range(session, start, sequence, WINDOW_CAP).await?;
        window.older.retain(|item| item.turn_id == turn);
        window.partial = true;
        Ok(())
    }

    /// The newest items before the cursor, grown back to the start of their oldest turn. The start
    /// is returned when the window reaches it.
    async fn read_tail(&self, session: &str, cursor: Cursor) -> Result<(Window, Option<i64>), Error> {
        let before = if cursor.from > 0 { 0 } else { cursor.before };
        let mut window = Window { at_tail: before == 0, ..Window::default() };
        let (pick, newest) = if cursor.from > 0 {
            let after = i64::try_from(cursor.from.min(1 << 62)).unwrap_or(1 << 62) + 1;
            (self.store.transcript(session, after, 1).await?.into_iter().next(), Vec::new())
        } else {
            let limit = if cursor.limit == 0 { DEFAULT_LIMIT } else { cursor.limit.min(LIMIT_MAX) };
            let newest = self.store.transcript(session, before, limit).await?;
            (newest.first().cloned(), newest)
        };
        let Some(pick) = pick else {
            window.items = self.store.transcript_range(session, 0, before, WINDOW_CAP).await?;
            window.items.extend(newest);
            return Ok((window, None));
        };
        let start = self.start_of_turn(session, &pick.turn_id).await?;
        let up_to = newest.first().map_or(before, |item| item.sequence);
        let room = WINDOW_CAP.saturating_sub(newest.len());
        if room > 0 && (up_to == 0 || start < up_to) {
            window.items = self.store.transcript_range(session, start, up_to, room).await?;
        }
        window.items.extend(newest);
        let whole = window.items.first().is_some_and(|item| item.sequence == start);
        Ok((window, whole.then_some(start)))
    }

    /// The whole turn that holds the item at `sequence`.
    async fn read_turn(&self, session: &str, sequence: u64) -> Result<(Window, Option<i64>), Error> {
        let missing = || Error::new(Code::TranscriptItemNotFound, "no transcript item has this sequence");
        let cursor = i64::try_from(sequence).ok().and_then(|cursor| cursor.checked_add(1));
        let cursor = cursor.ok_or_else(|| Error::new(Code::InvalidArgument, "transcript sequence out of range"))?;
        let at = self.store.transcript(session, cursor, 1).await?.into_iter().next();
        let at = at.filter(|item| seq(item.sequence) == sequence).ok_or_else(missing)?;
        let turn = at.turn_id.clone();
        let start = self.start_of_turn(session, &turn).await?;
        let mut window = Window::default();
        if start < at.sequence {
            window.items = self.store.transcript_range(session, start, at.sequence, WINDOW_CAP).await?;
        }
        window.items.push(at);
        // Grow forward to the end of the turn.
        loop {
            let after = window.items.last().map_or(0, |item| item.sequence);
            let newer = self.store.transcript_after(session, after, CHUNK).await?;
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
        Ok((window, Some(start)))
    }

    async fn start_of_turn(&self, session: &str, turn: &str) -> Result<i64, Error> {
        let start = self.store.turn_start(session, turn).await?;
        start.ok_or_else(|| Error::new(Code::Internal, "a transcript turn that holds an item has no start"))
    }
}
