//! A document shown for reading: its pieces in one column, of which only those near the screen are drawn
//! (`ui_kit::measured_column`). A document over `READING_MAX`, or one the parser finds too deep or too slow, is read in
//! its source instead.
//!
//! The pieces come from the parser, off the UI thread (`fugue_docview::pieces`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fugue_docview::{piece_of, Answered, CodeCopy, Follow, Piece, Read, Refusal};
use futures_util::future::{select, Either};
use gpui::prelude::*;
use gpui::{div, Context, FocusHandle, KeyDownEvent, SharedString};
use gpui_component::input::SelectAll;
use ui_kit::{flash, measured_column, px, scrollbar_for, waiting_rows, ColumnItem, ColumnState, Tokens, MEASURE_BUDGET, TEXT_BODY};

use fugue_store::{FileBody, FileRead};

use crate::page_marks::EDGE;
use crate::page_marks::{PageMarks, Press};
use crate::slot::{CodeAction, CodeSlot, TabKey};
use crate::words;

/// The largest document drawn for reading: the limit measured for opening and scrolling it.
pub(crate) const READING_MAX: usize = 256 * 1024;
/// How far an arrow key moves.
const LINE: f32 = 40.0;
/// A named line this many lines into its piece is scrolled to inside it.
const NEAR: u32 = 8;
/// A document that takes longer to read than this is shown as its source.
pub(crate) const LIMIT: Duration = Duration::from_secs(3);

/// What reads a document: `fugue_docview::read_pieces`.
pub(crate) type ReadPieces = fn(Arc<str>) -> Answered<Read>;

/// The reading view of one file: kept while its tab is, so that it is found as it was left.
pub(crate) struct Reading {
    pub(crate) column: ColumnState,
    pub(crate) pieces: Rc<Vec<Piece>>,
    content: Arc<str>,
    /// The pieces are not yet of `content`.
    stale: bool,
    /// Why `content` is to be shown as its source.
    refused: Option<Refusal>,
    /// A line to go to once the pieces are there, 0-based, and the number of the jump that named it.
    wanted: Option<(u32, Option<u64>)>,
    /// The last jump the column was sent on, and the number the column gave it.
    sent: Option<(u64, u64)>,
    /// The piece a jump went to, and the number of the jump: it is tinted for a moment.
    pub(crate) lit: Option<(usize, u64)>,
    /// The line last told of, so that a scroll is told once per line.
    told: u32,
}

impl Reading {
    /// A page of `content` with `line` (0-based) at its top.
    pub(crate) fn new(content: &Arc<str>, line: u32) -> Self {
        let wanted = (line > 0).then_some((line, None));
        let column = ColumnState::new(MEASURE_BUDGET);
        let content = content.clone();
        Self { column, pieces: Rc::default(), content, stale: true, refused: None, wanted, sent: None, lit: None, told: line }
    }

    /// Takes the text of another read of the same file; the person stays at their line.
    pub(crate) fn take(&mut self, content: &Arc<str>) {
        // The text held stays the same one, so that the parse under way still finds its page.
        if Arc::ptr_eq(&self.content, content) || self.content == *content {
            return;
        }
        self.content = content.clone();
        (self.stale, self.refused) = (true, None);
    }

    /// The pieces, when they are those of the text last taken.
    pub(crate) fn current(&self) -> Option<Rc<Vec<Piece>>> {
        (!self.stale).then(|| self.pieces.clone())
    }

    /// A view that leaves the screen tints nothing when it is back; its column keeps the place.
    pub(crate) fn hold(&mut self) {
        self.lit = None;
    }

    /// Puts `line` (0-based) at the top, unless the page already stands there, piece and offset.
    pub(crate) fn stand_at(&mut self, line: u32) {
        if self.line() != Some(line) {
            self.wanted = Some((line, None));
            self.arrive();
        }
    }

    /// Takes the view to `line`, 1-based.
    pub(crate) fn go_to(&mut self, line: u32, jump: u64) {
        self.wanted = Some((line.saturating_sub(1), Some(jump)));
        self.arrive();
    }

    /// Whether the page still stands where jump `jump` took it, or is on its way: also while the pieces are
    /// being read, when the column has not been told yet.
    pub(crate) fn stayed(&self, jump: u64) -> bool {
        let waits = self.wanted.is_some_and(|(_, wanted)| wanted == Some(jump));
        waits || self.sent.is_some_and(|(sent, number)| sent == jump && self.column.stayed(number))
    }

    /// Goes to the place named `name`; `None` while the document is not read, else whether it has one.
    pub(crate) fn seek(&mut self, name: &str, jump: u64) -> Option<bool> {
        if self.pieces.is_empty() || self.stale {
            return None;
        }
        let line = self.pieces.iter().flat_map(|piece| piece.anchors.iter()).find(|(is, _)| is == name).map(|(_, line)| *line);
        if let Some(line) = line {
            self.go_to(line + 1, jump);
        }
        Some(line.is_some())
    }

    /// Sends the column to the wanted line, once there are pieces.
    fn arrive(&mut self) {
        let Some((line, jump)) = self.wanted.filter(|_| !self.stale) else { return };
        self.wanted = None;
        let at = piece_of(&self.pieces, line);
        let Some(piece) = self.pieces.get(at) else { return };
        let into = line.saturating_sub(piece.line);
        // A line a jump named is left a little below the top.
        let into = match jump {
            Some(_) if into <= NEAR => 0,
            Some(_) => into - NEAR / 2,
            None => into,
        };
        self.column.go_to(at, into as f32 / piece.lines as f32);
        if let Some(jump) = jump {
            self.sent = Some((jump, self.column.jumps()));
        }
        self.lit = jump.map(|jump| (at, jump));
    }

    fn set_pieces(&mut self, cut: Vec<Piece>) {
        let item = |piece: &Piece| ColumnItem { key: piece.text.clone(), lines: piece.lines };
        // With the text above the view unchanged the place stands as it is, piece and offset. Otherwise it is the line
        // read now, however far the person has gone while the new text was parsed.
        let top = self.column.top().0;
        let above = |cut_of: &[Piece]| cut_of.get(..top).map(|above| above.iter().map(|piece| piece.text.clone()).collect::<Vec<_>>());
        let kept = !self.pieces.is_empty() && top < cut.len() && above(&self.pieces) == above(&cut);
        if !kept {
            self.wanted = self.wanted.or_else(|| Some((self.line()?, None)));
        }
        self.column.set_items(cut.iter().map(item).collect());
        (self.pieces, self.stale, self.lit) = (Rc::new(cut), false, None);
        self.arrive();
    }

    /// This text is not read into pieces. True when a jump named a line of it.
    fn refuse(&mut self, why: Refusal) -> bool {
        self.column.set_items(Vec::new());
        (self.pieces, self.refused, self.stale) = (Rc::default(), Some(why), false);
        self.wanted.take().is_some_and(|(_, jump)| jump.is_some())
    }

    /// Whether `content` is a text this page was refused for.
    fn refused(&self, content: &Arc<str>) -> Option<Refusal> {
        self.refused.filter(|_| Arc::ptr_eq(&self.content, content) || self.content == *content)
    }

    /// The line at the top of the view, 0-based; `None` while the view has somewhere to go.
    pub(crate) fn line(&self) -> Option<u32> {
        if self.wanted.is_some() {
            return None;
        }
        let (at, part) = self.column.place()?;
        let piece = self.pieces.get(at)?;
        Some(piece.line + (part * piece.lines as f32) as u32)
    }

    fn key(&mut self, key: &str) -> bool {
        let page = self.column.view_height() * 0.9;
        match key {
            "up" => self.column.scroll_by(-px(LINE)),
            "down" => self.column.scroll_by(px(LINE)),
            "pageup" => self.column.scroll_by(-page),
            "pagedown" | "space" => self.column.scroll_by(page),
            "home" => self.column.to_start(),
            "end" => self.column.to_end(),
            _ => return false,
        }
        true
    }

    /// The page. `copy` makes the code blocks of one piece copy, `follow` hears its links.
    pub(crate) fn page(
        &mut self,
        key: &TabKey,
        copy: Rc<dyn Fn(usize) -> CodeCopy>,
        follow: Follow,
        (marks, press): (Rc<PageMarks>, Press),
        focus: &FocusHandle,
        cx: &mut Context<CodeSlot>,
    ) -> gpui::AnyElement {
        // Nothing of a document is drawn before the parser has answered for it.
        if self.pieces.is_empty() {
            return waiting_rows("code-waiting", "Reading the file", cx).into_any_element();
        }
        let id = SharedString::from(format!("code-doc:{}:{}:{}", key.0, key.1, key.2));
        let (pieces, lit, name) = (self.pieces.clone(), self.lit, id.clone());
        let draw = Rc::new(move |at: usize, window: &mut gpui::Window, cx: &mut gpui::App| {
            let Some(piece) = pieces.get(at) else { return gpui::Empty.into_any_element() };
            let body = fugue_docview::markdown(SharedString::from(format!("{name}:{at}")), piece.text.clone(), None, copy(at));
            let mark = lit.filter(|(held, _)| *held == at).map(|(_, jump)| {
                let fill = Tokens::of(cx).tone_info.bg;
                flash(SharedString::from(format!("{name}:lit:{jump}")), div().size_full().bg(fill), window, cx)
            });
            let page = div()
                .w_full()
                .px_4()
                .pt(px(if at == 0 { 16.0 } else { 14.0 }))
                .pb(px(14.0))
                .relative()
                .text_size(px(TEXT_BODY))
                .children(mark.map(|mark| div().absolute().inset_0().child(mark)))
                .child(div().debug_selector(|| "page-text".into()).child(body.following(piece, follow.clone())))
                .into_any_element();
            // The room the slot keeps round a file is here on the left, so that a red line can be pressed from the
            // slot's edge.
            let page = div().w_full().pl(px(EDGE)).child(page).into_any_element();
            marks.around(at, page, press.clone(), cx)
        });
        let slot = cx.entity();
        let of = key.clone();
        let settled = Rc::new(move |cx: &mut gpui::App| {
            slot.update(cx, |slot, cx| {
                let Some(page) = slot.readings.get_mut(&of) else { return };
                // A tint that has left the screen is over: it does not start again on the way back.
                if page.lit.is_some_and(|(at, _)| !page.column.drawn().iter().any(|piece| piece.0 == at)) {
                    page.lit = None;
                }
                if let Some(line) = page.line().filter(|line| *line != page.told) {
                    page.told = line;
                    cx.emit(CodeAction::Scrolled);
                }
            })
        });
        let page = div()
            .id(id)
            .size_full()
            .track_focus(focus)
            // A page of many views selects one of them only; all of a document is selected in its source.
            .capture_action(cx.listener(|this, _: &SelectAll, _, cx| {
                cx.stop_propagation();
                this.select_all_in_source(cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let bare = !event.keystroke.modifiers.modified();
                if bare && this.reading_of_view().is_some_and(|reading| reading.key(&event.keystroke.key)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(measured_column(self.column.clone(), draw, settled));
        scrollbar_for(div().size_full().child(page), &self.column).h_full().into_any_element()
    }
}

impl CodeSlot {
    /// True when the file in view is a document shown for reading.
    pub(crate) fn reading(&self) -> bool {
        let source = self.code.active().is_some_and(|(_, tab)| tab.source);
        !source && self.unreadable().is_none() && self.reads.shown().is_some_and(|read| words::is_document(&read.language))
    }

    /// Why the file in view cannot be drawn for reading, when it cannot.
    pub(crate) fn unreadable(&self) -> Option<&'static str> {
        let Some(FileRead { body: FileBody::Text { content, .. }, .. }) = self.reads.shown() else { return None };
        if content.len() > READING_MAX {
            return Some("Too large to read here: it is shown as source");
        }
        let page = self.readings.get(&self.active_key()?)?;
        page.refused(content).map(|why| match why {
            Refusal::Nested => "Nested too deeply to read here: it is shown as source",
            Refusal::Expands => "Its repeated footnotes and references are too much to read here: it is shown as source",
            Refusal::Slow => "Takes too long to read here: it is shown as source",
        })
    }

    /// Has the next text read that waits for it, the one in view first. One thread at a time for the slot: one past the
    /// limit is waited for, as it cannot be stopped.
    pub(crate) fn parse_next(&mut self, cx: &mut Context<Self>) {
        if self.parsing.is_some() {
            return;
        }
        let waits = |page: &&Reading| page.stale && page.refused.is_none();
        let in_view = self.active_key().and_then(|key| self.readings.get(&key)).filter(waits);
        let Some(content) = in_view.or_else(|| self.readings.values().find(waits)).map(|page| page.content.clone()) else { return };
        let answered = (self.read_pieces)(content.clone());
        self.parsing = Some(cx.spawn(async move |slot, cx| {
            let limit = cx.background_executor().timer(LIMIT);
            let cut = match select(answered, limit).await {
                Either::Left((cut, _)) => cut.unwrap_or(Err(Refusal::Slow)),
                Either::Right((_, late)) => {
                    late.give_up();
                    slot.update(cx, |slot, cx| slot.parsed(&content, Err(Refusal::Slow), cx)).ok();
                    drop(late.await);
                    Err(Refusal::Slow)
                }
            };
            slot.update(cx, |slot, cx| {
                slot.parsed(&content, cut, cx);
                slot.parsing = None;
                slot.parse_next(cx);
            })
            .ok();
        }));
    }

    /// Hands the pieces to the page that still holds `content` and waits for them.
    fn parsed(&mut self, content: &Arc<str>, cut: Read, cx: &mut Context<Self>) {
        let holds = |page: &Reading| page.stale && Arc::ptr_eq(&page.content, content);
        let in_view = self.active_key();
        let Some((key, page)) = self.readings.iter_mut().find(|(_, page)| holds(page)) else { return };
        match cut {
            Ok(cut) => page.set_pieces(cut),
            // The source view goes to the line that was named. A page behind does not take the place of the jump
            // the one in view waits for: its tab holds its line.
            Err(why) => {
                if page.refuse(why) && in_view.as_ref() == Some(key) {
                    self.pending = Some(key.clone());
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn select_all_in_source(&mut self, cx: &mut Context<Self>) {
        self.select_all = true;
        cx.emit(CodeAction::Source(true));
    }

    pub(crate) fn reading_of_view(&mut self) -> Option<&mut Reading> {
        let key = self.active_key()?;
        self.readings.get_mut(&key)
    }
}
