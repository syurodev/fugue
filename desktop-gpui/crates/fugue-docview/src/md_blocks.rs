//! Markdown with scrolling code blocks (FUG-441). The text is split at its top-level fences (`fences`): prose stays a
//! `links::markdown` view, and each fenced block is a view of its own, drawn without wrapping inside a horizontal scroll
//! area, so a long line is reached by scrolling the block and not cut or folded. Both pieces keep the host's link policy.
//!
//! Splitting has limits, because each part is parsed on its own: a link reference definition or a footnote in one part does
//! not resolve in another, an ordered list that continues after a fence restarts at its written number, and a fence inside a
//! raw HTML block is split out.
//!
//! Prose is cut once more (`alerts.rs`): a GitHub alert becomes a callout (`md_alert.rs`) and display math its source in a code block.
//!
//! The first part keeps the view id a whole-text view has, so a text that gains its first fence mid-stream keeps its parsed
//! state and selection. The split is kept per item, so an unchanged text reuses the same part strings.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, ElementId, Entity, SharedString, Window};
use gpui_component::text::{TextView, TextViewState};

use crate::code_copy::{self, CodeCopy};
use crate::diagram_view;
use crate::fences::{closed, ends_open, left_open};
use crate::images::{self, ImageContext};
use crate::judged::{self, Judged};
use crate::links;
use crate::md_alert;
use crate::parts::View;
use crate::pieces::Piece;
use fugue_store::TranscriptRowSpec;
use ui_kit::h_scroll;
use ui_kit::px;

/// Gap between a block and the prose next to it, the same as between paragraphs.
const PART_GAP: f32 = 12.0;

use crate::file_menu;
use crate::file_refs::OpenFile;
use crate::linking::Linked;

/// The parts of one text; `None` when it is drawn whole.
#[derive(Default)]
struct Split {
    source: Option<SharedString>,
    settled: bool,
    parts: Option<Vec<View>>,
    judged: Judged,
}

impl Split {
    /// `settled` says that the message is whole.
    fn refresh(&mut self, id: &ElementId, source: &SharedString, settled: bool, cx: &mut Context<Self>) {
        if self.source.as_ref() != Some(source) || self.settled != settled {
            self.judged.forget();
        } else if !self.judged.waiting {
            return;
        }
        let row = judged::Row { id, holder: cx.weak_entity().into() };
        self.parts = self.judged.parts(&row, source, settled, cx);
        (self.source, self.settled) = (Some(source.clone()), settled);
    }
}

/// The state of one part's view, our own at every length: the Kit parses a long text behind the screen, and a column
/// must not take its height for the height of the text. Each part has its own, told apart by its place.
fn part_state(id: ElementId, part: usize, cut: bool, source: &str, window: &mut Window, cx: &mut App) -> Entity<TextViewState> {
    let name = if cut { format!("text:{part}:cut") } else { format!("text:{part}") };
    let key = ElementId::NamedChild(Arc::new(id), name.into());
    let held = source.to_owned();
    let state = window.use_keyed_state(key, cx, move |_, cx| TextViewState::markdown(&held, cx));
    state.update(cx, |state, cx| state.set_text(source, cx));
    state
}

/// The one way a text of `MdBlocks` reaches a view. `writing` says that the message may still grow,
/// `streams` that words added to it fade in.
fn text_view(
    id: ElementId,
    part: usize,
    source: SharedString,
    writing: bool,
    streams: bool,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    let noted = SharedString::from(format!("{id}:{part}"));
    ui_kit::note_writing(noted, writing.then(|| (source.clone(), left_open as ui_kit::FenceOpen)));
    // A view keeps the colours of a block: a message cut off inside a fence gets a new one, to colour what stayed plain.
    let cut = !writing && ends_open(&source);
    let state = part_state(id, part, cut, &source, window, cx);
    if state.read(cx).is_parsing() {
        ui_kit::mark_unread(cx);
    }
    TextView::new(&state).stream_fade(streams && !ui_kit::motion_off(window, cx))
}

/// A text view drawn as it is, in a box that says a file's name may hold the keyboard there.
fn prose(view: TextView) -> AnyElement {
    file_menu::may_name(div().w_full().min_w_0()).child(view).into_any_element()
}

#[derive(IntoElement)]
pub struct MdBlocks {
    id: ElementId,
    source: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    images: Option<ImageContext>,
    copy: CodeCopy,
    doors: links::Doors,
    /// Whether words added later fade in.
    streams: bool,
    /// The parts of a piece of a document, made where it was read.
    ready: Option<Arc<[View]>>,
    /// The text will not grow, though the host annotates none of it.
    whole: bool,
}

pub fn markdown(id: impl Into<ElementId>, source: SharedString, spec: Option<Arc<TranscriptRowSpec>>, copy: CodeCopy) -> MdBlocks {
    MdBlocks { id: id.into(), source, spec, images: None, copy, doors: links::Doors::default(), streams: false, ready: None, whole: false }
}

impl MdBlocks {
    /// Draws `piece` of a document, whose text this view was made with: its parts as they were read and asked about.
    /// Every link is clickable and hands its destination to `follow`: a file's links are judged one at a time.
    pub fn following(mut self, piece: &Piece, follow: links::Follow) -> Self {
        (self.ready, self.doors.follow) = (Some(piece.drawn.clone()), Some(follow));
        self
    }

    /// Says that the text is whole, for one that never gets a spec; `false` leaves that to the spec.
    pub fn whole(mut self, whole: bool) -> Self {
        self.whole = whole;
        self
    }

    /// Words that a later draw adds at the end of this text fade in: for a reply that is being written.
    pub fn streaming(mut self) -> Self {
        self.streams = true;
        self
    }

    /// Makes the files the host listed in this text clickable.
    pub fn with_files(mut self, open: OpenFile) -> Self {
        self.doors.files = Some(open);
        self
    }

    /// Attaches live transcript image state so annotated local images auto-load and remote allowed
    /// images render as click-to-load placeholders (FUG-554).
    pub fn with_images(mut self, images: ImageContext) -> Self {
        self.images = Some(images);
        self
    }
}

impl RenderOnce for MdBlocks {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let asked = self.spec.clone().zip(self.doors.files.clone());
        let drawn = self.blocks(window, cx);
        match asked {
            Some((spec, open)) => file_menu::area(div().w_full().min_w_0(), spec, open).child(drawn).into_any_element(),
            None => drawn,
        }
    }
}

impl MdBlocks {
    fn blocks(mut self, window: &mut Window, cx: &mut App) -> AnyElement {
        if let (Some(spec), Some(img_ctx)) = (self.spec.as_deref(), self.images.as_ref()) {
            let paths = images::idle_local_paths(spec, &img_ctx.local);
            if !paths.is_empty() {
                let load = img_ctx.load_local.clone();
                window.defer(cx, move |_, cx| load(paths, cx));
            }
        }
        if let Some(spec) = self.spec.as_ref().filter(|_| self.doors.files.is_some()) {
            let linked = window.use_keyed_state((self.id.clone(), "files"), cx, |_, _| Linked::default());
            linked.update(cx, |linked, cx| linked.refresh(&self.id, &self.source, spec, cx));
            self.source = linked.read(cx).text.clone();
        }
        // The host annotates a message once it is whole; a piece of a document was read whole.
        let writing = self.spec.is_none() && self.ready.is_none() && !self.whole;
        let (mut source, streams) = (self.source, self.streams);
        let parts = match self.ready.as_deref() {
            Some([View::Prose(whole)]) => {
                source = whole.clone();
                None
            }
            Some(parts) => Some(parts.to_vec()),
            None => {
                let state = window.use_keyed_state((self.id.clone(), "split"), cx, |_, _| Split::default());
                // The host annotates a message once it is whole.
                let settled = self.spec.is_some();
                state.update(cx, |split, cx| split.refresh(&self.id, &source, settled, cx));
                state.read(cx).parts.clone()
            }
        };
        let Some(parts) = parts else {
            let view = text_view(self.id, 0, source.clone(), writing, streams, window, cx);
            return prose(links::markdown(view, source, self.spec, self.copy, 0, self.doors));
        };
        let views = parts.into_iter().enumerate().map(|(ix, part)| {
            let id = self.id.clone();
            let view: AnyElement = match part {
                View::Code { source, language, code }
                    if language.as_deref() == Some("mermaid") && closed(&source) && diagram_view::drawn(cx) =>
                {
                    let header = code_copy::header(&self.copy, format!("{ix}:0"), language, code.clone(), cx);
                    let shown = links::markdown(
                        text_view(id.clone(), ix, source.clone(), writing, streams, window, cx),
                        source,
                        self.spec.clone(),
                        self.copy.clone(),
                        ix,
                        self.doors.clone(),
                    )
                    .style(code_copy::headed_block_style())
                    .code_block_actions(|_, _, _| div());
                    let inner = file_menu::may_name(div().w_full().whitespace_nowrap()).child(shown);
                    let shown = h_scroll(id.clone(), inner).into_any_element();
                    let block = SharedString::from(format!("diagram:{}:{ix}", self.copy.owner));
                    diagram_view::block(block, code, header, shown, self.copy.hold.clone(), window, cx)
                }
                View::Code { source, language, code } => {
                    // The block's own header would scroll away with a long line, so it is drawn over the scroll area.
                    let header = code_copy::header(&self.copy, format!("{ix}:0"), language, code, cx);
                    let view = links::markdown(
                        text_view(id.clone(), ix, source.clone(), writing, streams, window, cx),
                        source,
                        self.spec.clone(),
                        self.copy.clone(),
                        ix,
                        self.doors.clone(),
                    )
                    .style(code_copy::bare_block_style())
                    .code_block_actions(|_, _, _| div());
                    let scroll = h_scroll(id, file_menu::may_name(div().w_full().whitespace_nowrap()).child(view));
                    code_copy::card(cx)
                        .child(scroll)
                        // Held by both sides of the card, so the header is never wider than it.
                        .child(div().absolute().top(px(code_copy::HEADER_TOP)).left_2().right_2().flex().justify_end().child(header))
                        .into_any_element()
                }
                View::Prose(text) => {
                    let view = text_view(id, ix, text.clone(), writing, streams, window, cx);
                    prose(links::markdown(view, text, self.spec.clone(), self.copy.clone(), ix, self.doors.clone()))
                }
                View::Alert { kind, title, body } => {
                    let body = (!body.trim().is_empty()).then(|| {
                        let view = text_view(id, ix, body.clone(), writing, streams, window, cx);
                        prose(links::markdown(view, body, self.spec.clone(), self.copy.clone(), ix, self.doors.clone()))
                    });
                    md_alert::callout(kind, title, body, cx)
                }
                View::Image { alt, src } => {
                    let img_id = ElementId::from(SharedString::from(format!("{id}:img:{ix}")));
                    images::render_image(img_id, alt, src, self.spec.as_deref(), self.images.as_ref(), cx)
                }
            };
            // Part 0 sits at the path a whole-text view has; the others are told apart by their position.
            if ix == 0 {
                view
            } else {
                div().id(("part", ix)).w_full().child(view).into_any_element()
            }
        });
        div().w_full().min_w_0().flex().flex_col().gap(px(PART_GAP)).children(views).into_any_element()
    }
}

#[cfg(test)]
#[path = "part_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "streaming_tests.rs"]
mod streaming_tests;
