//! A document shown for reading: its pieces in a list, so that only those in view are laid out, and so that the place
//! is held by piece and not by pixels. The Kit forgets what is not drawn, and reads a long text behind the screen; a
//! scroll kept in pixels would be cut short by the empty first frame and lost.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use fugue_docview::{chunk_of, chunks, Chunk, CodeCopy, Follow};
use gpui::prelude::*;
use gpui::{canvas, div, list, Context, FocusHandle, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, SharedString};
use ui_kit::{flash, px, scrollbar_for, Tokens, TEXT_BODY};

use crate::slot::{CodeSlot, TabKey};

/// How far past the view pieces are laid out, so that a short scroll meets drawn ones.
const OVERDRAW: f32 = 300.0;
/// How far an arrow key moves.
const LINE: f32 = 40.0;
/// A piece this long, or with a diagram, is drawn a frame after it is laid out: it holds the height it had.
const LATE: usize = 4 * 1024;

/// The reading view of one file: kept while its tab is, so that it is found as it was left.
pub(crate) struct Reading {
    pub(crate) list: ListState,
    pub(crate) chunks: Rc<Vec<Chunk>>,
    content: Arc<str>,
    heights: Rc<Vec<Cell<Pixels>>>,
    width: Pixels,
    /// The piece a jump went to, and the number of the jump: it is tinted for a moment.
    pub(crate) lit: Option<(usize, u64)>,
}

fn blank(count: usize) -> Rc<Vec<Cell<Pixels>>> {
    Rc::new((0..count).map(|_| Cell::new(Pixels::ZERO)).collect())
}

impl Reading {
    pub(crate) fn new(content: &Arc<str>) -> Self {
        let chunks = Rc::new(chunks(content));
        let list = ListState::new(chunks.len(), ListAlignment::Top, px(OVERDRAW));
        let heights = blank(chunks.len());
        Self { list, chunks, content: content.clone(), heights, width: Pixels::ZERO, lit: None }
    }

    /// Takes the text of another read of the same file; the person stays at their piece.
    pub(crate) fn take(&mut self, content: &Arc<str>) {
        if Arc::ptr_eq(&self.content, content) || self.content == *content {
            self.content = content.clone();
            return;
        }
        let top = self.list.logical_scroll_top();
        self.chunks = Rc::new(chunks(content));
        self.content = content.clone();
        self.heights = blank(self.chunks.len());
        self.lit = None;
        self.list.reset(self.chunks.len());
        self.list.scroll_to(top);
    }

    /// Takes the view to the piece that holds `line`, 1-based.
    pub(crate) fn go_to(&mut self, line: u32, jump: u64) {
        let at = chunk_of(&self.chunks, line.saturating_sub(1));
        self.list.scroll_to(ListOffset { item_ix: at, offset_in_item: Pixels::ZERO });
        self.lit = Some((at, jump));
    }

    fn key(&self, key: &str) -> bool {
        let page = self.list.viewport_bounds().size.height * 0.9;
        match key {
            "up" => self.list.scroll_by(-px(LINE)),
            "down" => self.list.scroll_by(px(LINE)),
            "pageup" => self.list.scroll_by(-page),
            "pagedown" | "space" => self.list.scroll_by(page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to(ListOffset { item_ix: self.chunks.len(), offset_in_item: Pixels::ZERO }),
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
        focus: &FocusHandle,
        cx: &mut Context<CodeSlot>,
    ) -> gpui::AnyElement {
        // Another width wraps the text otherwise: no held height is true any more.
        let width = self.list.viewport_bounds().size.width;
        if width != self.width {
            self.width = width;
            self.heights.iter().for_each(|height| height.set(Pixels::ZERO));
        }
        let (chunks, heights, lit) = (self.chunks.clone(), self.heights.clone(), self.lit);
        let id = SharedString::from(format!("code-doc:{}:{}:{}", key.0, key.1, key.2));
        let doc = id.clone();
        let pieces = list(self.list.clone(), move |at, _, cx| {
            let Some(chunk) = chunks.get(at) else { return div().into_any_element() };
            let text = chunk.text.clone();
            let late = text.len() > LATE || text.contains("```mermaid");
            let body = fugue_docview::markdown(SharedString::from(format!("{doc}:{at}")), text, None, copy(at)).following(follow.clone());
            let held = heights.get(at).map(Cell::get).unwrap_or_default();
            let cell = heights.clone();
            let measure = canvas(
                move |bounds, _, _| {
                    if let Some(cell) = cell.get(at) {
                        cell.set(bounds.size.height);
                    }
                },
                |_, _, _, _| {},
            );
            let mark = lit.filter(|(piece, _)| *piece == at).map(|(_, jump)| {
                let fill = Tokens::of(cx).tone_info.bg;
                flash(SharedString::from(format!("{doc}:lit:{jump}")), div().size_full().bg(fill), cx)
            });
            div()
                .w_full()
                .px_4()
                .pt(px(if at == 0 { 16.0 } else { 14.0 }))
                .pb(px(14.0))
                .relative()
                .when(late, |el| el.min_h(held))
                .text_size(px(TEXT_BODY))
                .children(mark.map(|mark| div().absolute().inset_0().child(mark)))
                .child(body)
                .child(measure.absolute().inset_0())
                .into_any_element()
        })
        .size_full();
        let state = self.list.clone();
        let focus = focus.clone();
        let page = div()
            .id(id)
            .size_full()
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let bare = !event.keystroke.modifiers.modified();
                if bare && this.reading_of_view().is_some_and(|reading| reading.key(&event.keystroke.key)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(pieces);
        scrollbar_for(page, &state).h_full().into_any_element()
    }
}
