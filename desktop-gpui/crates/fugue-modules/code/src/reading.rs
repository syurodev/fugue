//! A document shown for reading: every piece of it drawn in one scrolling column, so that a selection, the scroll bar
//! and a place in it are what they seem. A document over `READING_MAX` is read in its source instead.
//!
//! The pieces come from the parser, off the UI thread (`fugue_docview::pieces`). A line or a saved place to go to is
//! held until its piece is laid out.

use std::rc::Rc;
use std::sync::Arc;

use fugue_docview::{piece_of, pieces, CodeCopy, Follow, Piece};
use gpui::prelude::*;
use gpui::{div, point, Context, FocusHandle, KeyDownEvent, Pixels, ScrollHandle, SharedString, Task};
use gpui_component::input::SelectAll;
use ui_kit::{flash, px, scrollbar_for, Tokens, TEXT_BODY};

use crate::slot::{CodeAction, CodeSlot, TabKey};

/// The largest document drawn for reading; the measured limit for a smooth scroll.
pub(crate) const READING_MAX: usize = 256 * 1024;
/// How far an arrow key moves.
const LINE: f32 = 40.0;
/// A named line this many lines into its piece is scrolled to inside it.
const NEAR: u32 = 8;
/// A piece with more bytes than this, or with a diagram, is read by the Kit behind the screen: until then it is short.
const LATE: usize = 4 * 1024;
/// A piece this tall has been read.
const DRAWN: f32 = 48.0;

/// Where the view is to go, once the piece is laid out.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Aim {
    /// A line, 0-based; `lit` is the number of the jump that named it.
    Line { line: u32, lit: Option<u64> },
    /// A piece and how far into it.
    Place { piece: usize, within: Pixels },
}

/// The reading view of one file: kept while its tab is, so that it is found as it was left.
pub(crate) struct Reading {
    pub(crate) scroll: ScrollHandle,
    pub(crate) pieces: Rc<Vec<Piece>>,
    content: Arc<str>,
    aim: Option<Aim>,
    /// Where the aim last put the view: asked for once, so that a view that cannot get there asks no more frames.
    put: Option<Pixels>,
    /// The piece a jump went to, and the number of the jump: it is tinted for a moment.
    pub(crate) lit: Option<(usize, u64)>,
    /// The line last told of, so that a scroll is told once per line.
    told: u32,
    _parsing: Option<Task<()>>,
}

impl Reading {
    /// A page of `content` with `line` (0-based) at its top.
    pub(crate) fn new(content: &Arc<str>, line: u32, cx: &mut Context<CodeSlot>) -> Self {
        let aim = (line > 0).then_some(Aim::Line { line, lit: None });
        let parsing = Some(parse(content.clone(), cx));
        let (scroll, pieces) = (ScrollHandle::new(), Rc::default());
        Self { scroll, pieces, content: content.clone(), aim, put: None, lit: None, told: line, _parsing: parsing }
    }

    /// Takes the text of another read of the same file; the person stays at their piece.
    pub(crate) fn take(&mut self, content: &Arc<str>, cx: &mut Context<CodeSlot>) {
        let same = Arc::ptr_eq(&self.content, content) || self.content == *content;
        self.content = content.clone();
        if same {
            return;
        }
        self.hold();
        self._parsing = Some(parse(content.clone(), cx));
    }

    /// Keeps the place, for a view that is about to leave the screen or be drawn anew.
    pub(crate) fn hold(&mut self) {
        if self.aim.is_none() && !self.pieces.is_empty() {
            let (piece, within) = self.top();
            self.aim = Some(Aim::Place { piece, within });
            self.put = None;
        }
        self.lit = None;
    }

    /// Takes the view to `line`, 1-based.
    pub(crate) fn go_to(&mut self, line: u32, jump: u64) {
        self.aim = Some(Aim::Line { line: line.saturating_sub(1), lit: Some(jump) });
        self.put = None;
    }

    /// The piece at the top of the view and how far into it the view is.
    fn top(&self) -> (usize, Pixels) {
        let piece = self.scroll.top_item();
        let within = self.scroll.bounds_for_item(piece).map(|bounds| self.scroll.bounds().top() - bounds.top() - self.scroll.offset().y);
        (piece, within.unwrap_or_default().max(Pixels::ZERO))
    }

    /// The line at the top of the view, 0-based; `None` while the view has somewhere to go.
    pub(crate) fn line(&self) -> Option<u32> {
        if self.aim.is_some() {
            return None;
        }
        let (at, within) = self.top();
        let piece = self.pieces.get(at)?;
        let height = self.scroll.bounds_for_item(at)?.size.height;
        let part = if height > Pixels::ZERO { within / height } else { 0.0 };
        Some(piece.line + (part * piece.lines as f32) as u32)
    }

    /// Puts the view where it was aimed, as far as what is laid out allows; true when it moved, which takes another
    /// frame to show.
    fn settle(&mut self) -> bool {
        let Some(aim) = self.aim else { return false };
        let piece = match aim {
            Aim::Line { line, .. } => piece_of(&self.pieces, line),
            Aim::Place { piece, .. } => piece.min(self.pieces.len().saturating_sub(1)),
        };
        let (Some(held), Some(bounds)) = (self.pieces.get(piece), self.scroll.bounds_for_item(piece)) else { return false };
        let within = match aim {
            Aim::Line { line, lit } => {
                if let Some(jump) = lit {
                    self.lit = Some((piece, jump));
                }
                let into = line.saturating_sub(held.line);
                let far = if into > NEAR { into - NEAR / 2 } else { 0 };
                bounds.size.height * (far as f32 / held.lines as f32).min(1.0)
            }
            Aim::Place { within, .. } => within,
        };
        let lowest = -self.scroll.max_offset().y.abs();
        let want = (self.scroll.bounds().top() - bounds.top() - within).max(lowest).min(Pixels::ZERO);
        let read = self.pieces.iter().enumerate().take(piece + 1).all(|(at, held)| {
            let late = held.text.len() > LATE || held.text.contains("```mermaid");
            !late || self.scroll.bounds_for_item(at).is_some_and(|bounds| bounds.size.height > px(DRAWN))
        });
        let away = (self.scroll.offset().y - want).abs() > px(0.5);
        let moved = away && self.put != Some(want);
        if away {
            self.scroll.set_offset(point(Pixels::ZERO, want));
            self.put = Some(want);
        } else if read {
            self.aim = None;
        }
        moved
    }

    /// The person has taken the view somewhere: it is no longer sent anywhere.
    fn taken(&mut self) {
        self.aim = None;
    }

    fn key(&mut self, key: &str) -> bool {
        let page = self.scroll.bounds().size.height * 0.9;
        let (offset, lowest) = (self.scroll.offset().y, -self.scroll.max_offset().y.abs());
        let to = match key {
            "up" => offset + px(LINE),
            "down" => offset - px(LINE),
            "pageup" => offset + page,
            "pagedown" | "space" => offset - page,
            "home" => Pixels::ZERO,
            "end" => lowest,
            _ => return false,
        };
        self.taken();
        self.scroll.set_offset(point(Pixels::ZERO, to.max(lowest).min(Pixels::ZERO)));
        true
    }

    /// The page. `copy` makes the code blocks of one piece copy, `follow` hears its links.
    pub(crate) fn page(
        &mut self,
        key: &TabKey,
        copy: Rc<dyn Fn(usize) -> CodeCopy>,
        follow: Follow,
        focus: &FocusHandle,
        cx: &mut Context<CodeSlot>,
    ) -> gpui::AnyElement {
        // Bounds are those of the last frame: a place that moves the view asks for one more, and only then.
        // With no pieces yet there is nothing to wait a frame for: their arrival draws the page.
        let fresh = self.aim.is_some() && !self.pieces.is_empty() && self.scroll.bounds_for_item(0).is_none();
        if fresh || self.settle() {
            cx.defer_in_slot();
        } else if let Some(line) = self.line().filter(|line| *line != self.told) {
            self.told = line;
            let slot = cx.entity();
            cx.defer(move |cx| slot.update(cx, |_, cx| cx.emit(CodeAction::Scrolled)));
        }
        let id = SharedString::from(format!("code-doc:{}:{}:{}", key.0, key.1, key.2));
        let lit = self.lit;
        let column = self.pieces.iter().enumerate().map(|(at, piece)| {
            let body = fugue_docview::markdown(SharedString::from(format!("{id}:{at}")), piece.text.clone(), None, copy(at));
            let mark = lit.filter(|(held, _)| *held == at).map(|(_, jump)| {
                let fill = Tokens::of(cx).tone_info.bg;
                flash(SharedString::from(format!("{id}:lit:{jump}")), div().size_full().bg(fill), cx)
            });
            div()
                .w_full()
                .px_4()
                .pt(px(if at == 0 { 16.0 } else { 14.0 }))
                .pb(px(14.0))
                .relative()
                .text_size(px(TEXT_BODY))
                .children(mark.map(|mark| div().absolute().inset_0().child(mark)))
                .child(body.following(follow.clone()))
        });
        let page = div()
            .id(id.clone())
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(focus)
            // Nothing of a page is shown before it stands where it was left.
            .when(fresh, |el| el.opacity(0.0))
            .on_scroll(cx.listener(|this, _, _, cx| {
                if let Some(reading) = this.reading_of_view() {
                    reading.taken();
                }
                cx.notify();
            }))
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
            .children(column);
        scrollbar_for(div().size_full().child(page), &self.scroll).h_full().into_any_element()
    }
}

/// Cuts `content` off the UI thread and hands the pieces to the page that asked.
fn parse(content: Arc<str>, cx: &mut Context<CodeSlot>) -> Task<()> {
    let text = content.clone();
    let cut = cx.background_spawn(async move { pieces(&text) });
    cx.spawn(async move |slot, cx| {
        let cut = cut.await;
        slot.update(cx, |slot, cx| {
            if let Some(page) = slot.readings.values_mut().find(|page| Arc::ptr_eq(&page.content, &content)) {
                page.pieces = Rc::new(cut);
                cx.notify();
            }
        })
        .ok();
    })
}

/// Another frame for this slot, asked for from its own render.
trait Redraw {
    fn defer_in_slot(&mut self);
}

impl Redraw for Context<'_, CodeSlot> {
    fn defer_in_slot(&mut self) {
        let slot = self.entity();
        self.defer(move |cx| slot.update(cx, |_, cx| cx.notify()));
    }
}
