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
use gpui::{div, AnyElement, App, ElementId, Entity, SharedString, Window};
use gpui_component::text::{TextView, TextViewState};

use crate::alerts::{self, Block};
use crate::code_copy::{self, CodeCopy};
use crate::depth;
use crate::diagram_view;
use crate::fences::{closed, content, split, Part};
use crate::images::{self, ImageContext, ImageOrProse};
use crate::links;
use crate::md_alert;
use crate::pieces::{Definitions, Passed};
use fugue_store::TranscriptRowSpec;
use ui_kit::h_scroll;
use ui_kit::px;

/// Gap between a block and the prose next to it, the same as between paragraphs.
const PART_GAP: f32 = 12.0;

/// One part of a text, ready to draw.
#[derive(Clone)]
enum View {
    Prose(SharedString),
    /// A fenced block as written, with its language and its code for the header's caption and copy button.
    Code {
        source: SharedString,
        language: Option<SharedString>,
        code: SharedString,
    },
    Alert {
        kind: alerts::Kind,
        title: SharedString,
        body: SharedString,
    },
    Image {
        alt: SharedString,
        src: SharedString,
    },
}

use crate::file_refs::{self, OpenFile};

/// The text of a message with its listed files made links, kept while the text and the verdicts are the same.
#[derive(Default)]
struct Linked {
    of: Option<(SharedString, Arc<TranscriptRowSpec>)>,
    text: SharedString,
}

impl Linked {
    fn refresh(&mut self, source: &SharedString, spec: &Arc<TranscriptRowSpec>) {
        if !self.of.as_ref().is_some_and(|(held, of)| held == source && Arc::ptr_eq(of, spec)) {
            self.text = file_refs::linked(source, spec).map_or_else(|| source.clone(), SharedString::from);
            self.of = Some((source.clone(), spec.clone()));
        }
    }
}

/// The parts of one text; `None` when the text is plain prose, with no fence, alert or display math.
#[derive(Default)]
struct Split {
    source: Option<SharedString>,
    definitions: Definitions,
    parts: Option<Vec<View>>,
}

fn code(source: &str) -> View {
    let (language, code) = content(source);
    View::Code { source: source.to_owned().into(), language: language.map(|l| l.to_owned().into()), code: code.into() }
}

/// `text` with the definitions it refers to behind it; `None` when it needs none. One may refer to the next.
fn given(text: &str, definitions: &Definitions) -> Option<SharedString> {
    let mut with = text.to_owned();
    for (name, definition) in definitions.iter() {
        // A link's definition draws nothing, so every part takes it: its name may be wrapped over two lines here. A
        // footnote's is drawn, and its mark cannot be wrapped.
        let used = || !name.starts_with('^') || with.to_lowercase().contains(&format!("[{name}]"));
        if !text.contains(definition.as_ref()) && used() {
            with.push_str("\n\n");
            with.push_str(definition);
        }
    }
    (with.len() > text.len()).then(|| with.into())
}

/// The state of one part's view, our own at every length: the Kit parses a long text behind the screen, and a column
/// must not take its height for the height of the text. Each part has its own, told apart by its place.
fn part_state(id: ElementId, part: usize, source: &str, window: &mut Window, cx: &mut App) -> Entity<TextViewState> {
    let key = ElementId::NamedChild(Arc::new(id), format!("text:{part}").into());
    let held = source.to_owned();
    let state = window.use_keyed_state(key, cx, move |_, cx| TextViewState::markdown(&held, cx));
    state.update(cx, |state, cx| state.set_text(source, cx));
    state
}

/// What a view is handed for `source` of a document: itself when the reading thread found it drawable (`passed`),
/// else what is written. Nothing is parsed here.
fn handed(passed: &[SharedString], source: SharedString) -> SharedString {
    if passed.contains(&source) {
        return source;
    }
    depth::written(&source).into()
}

/// The one way a text of `MdBlocks` reaches a view. `passed` is a document's.
fn text_view(
    id: ElementId,
    part: usize,
    source: SharedString,
    passed: Option<&[SharedString]>,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    let source = match passed {
        Some(passed) => handed(passed, source),
        None => source,
    };
    let state = part_state(id, part, &source, window, cx);
    if state.read(cx).is_parsing() {
        ui_kit::mark_unread(cx);
    }
    TextView::new(&state)
}

fn views(source: &str) -> Vec<View> {
    let owned = |text: &str| SharedString::from(text.to_owned());
    let mut out = Vec::new();
    for part in split(source) {
        match part {
            Part::Code(text) => out.push(code(text)),
            Part::Prose(text) => out.extend(alerts::split(text).into_iter().flat_map(|block| {
                match block {
                    Block::Prose(text) => images::split_images(&text)
                        .into_iter()
                        .map(|piece| match piece {
                            ImageOrProse::Prose(p) => View::Prose(owned(p)),
                            ImageOrProse::Image { alt, src } => View::Image { alt: owned(alt), src: owned(src) },
                        })
                        .collect::<Vec<_>>(),
                    Block::Math(text) => vec![code(&text)],
                    Block::Alert { kind, title, body } => vec![View::Alert { kind, title: owned(&title), body: owned(&body) }],
                }
            })),
        }
    }
    out
}

/// The parts of a text as they are drawn; `None` when it is drawn whole. Each part is read on its own, so each is
/// given the definitions it refers to and does not hold.
fn arranged(source: &str, definitions: &Definitions) -> Option<Vec<View>> {
    let mut parts = views(source);
    let plain = matches!(parts.as_slice(), [View::Prose(_)]);
    let mut added = false;
    for part in &mut parts {
        let text = match part {
            View::Prose(text) => text,
            View::Alert { body, .. } => body,
            View::Code { .. } | View::Image { .. } => continue,
        };
        if let Some(with) = given(text, definitions) {
            (*text, added) = (with, true);
        }
    }
    (!plain || added).then_some(parts)
}

/// Every text `MdBlocks` hands a view for `source`.
pub(crate) fn texts(source: &SharedString, definitions: &Definitions) -> Vec<SharedString> {
    let text = |view| match view {
        View::Prose(text) => Some(text),
        View::Code { source, .. } => Some(source),
        View::Alert { body, .. } => Some(body),
        View::Image { .. } => None,
    };
    match arranged(source, definitions) {
        Some(parts) => parts.into_iter().filter_map(text).collect(),
        None => vec![source.clone()],
    }
}

impl Split {
    fn refresh(&mut self, source: &SharedString, definitions: &Definitions) {
        if self.source.as_ref() == Some(source) && self.definitions == *definitions {
            return;
        }
        self.parts = arranged(source, definitions);
        self.source = Some(source.clone());
        self.definitions = definitions.clone();
    }
}

#[derive(IntoElement)]
pub struct MdBlocks {
    id: ElementId,
    source: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    images: Option<ImageContext>,
    copy: CodeCopy,
    doors: links::Doors,
    definitions: Definitions,
    passed: Passed,
}

pub fn markdown(id: impl Into<ElementId>, source: SharedString, spec: Option<Arc<TranscriptRowSpec>>, copy: CodeCopy) -> MdBlocks {
    MdBlocks {
        id: id.into(),
        source,
        spec,
        images: None,
        copy,
        doors: links::Doors::default(),
        definitions: Definitions::default(),
        passed: Passed::default(),
    }
}

impl MdBlocks {
    /// What the text refers to and does not hold, for a piece of a document.
    pub fn defining(mut self, definitions: Definitions) -> Self {
        self.definitions = definitions;
        self
    }

    /// Which texts of a document a view may draw, from its piece. A text not among them is shown as written.
    pub fn passed(mut self, passed: Passed) -> Self {
        self.passed = passed;
        self
    }

    /// Makes every link clickable and hands its destination to `follow`: for a file, whose links the host has not
    /// listed beforehand and judges one at a time. A file is untrusted: what the view cannot draw of it is shown as
    /// written.
    pub fn following(mut self, follow: links::Follow) -> Self {
        self.doors.follow = Some(follow);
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
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let (Some(spec), Some(img_ctx)) = (self.spec.as_deref(), self.images.as_ref()) {
            let paths = images::idle_local_paths(spec, &img_ctx.local);
            if !paths.is_empty() {
                let load = img_ctx.load_local.clone();
                window.defer(cx, move |_, cx| load(paths, cx));
            }
        }
        if let Some(spec) = self.spec.as_ref().filter(|_| self.doors.files.is_some()) {
            let linked = window.use_keyed_state((self.id.clone(), "files"), cx, |_, _| Linked::default());
            linked.update(cx, |linked, _| linked.refresh(&self.source, spec));
            self.source = linked.read(cx).text.clone();
        }
        // A document: its links are followed one at a time, and its texts pass the gate (`handed`).
        let passed = self.doors.follow.is_some().then(|| self.passed.clone());
        let passed = passed.as_deref();
        let state = window.use_keyed_state((self.id.clone(), "split"), cx, |_, _| Split::default());
        state.update(cx, |split, _| split.refresh(&self.source, &self.definitions));
        let Some(parts) = state.read(cx).parts.clone() else {
            return links::markdown(text_view(self.id, 0, self.source, passed, window, cx), self.spec, self.copy, 0, self.doors)
                .into_any_element();
        };
        let views = parts.into_iter().enumerate().map(|(ix, part)| {
            let id = self.id.clone();
            let view: AnyElement = match part {
                View::Code { source, language, code }
                    if language.as_deref() == Some("mermaid") && closed(&source) && diagram_view::drawn(cx) =>
                {
                    let header = code_copy::header(&self.copy, format!("{ix}:0"), language, code.clone(), cx);
                    let shown = links::markdown(
                        text_view(id.clone(), ix, source, passed, window, cx),
                        self.spec.clone(),
                        self.copy.clone(),
                        ix,
                        self.doors.clone(),
                    )
                    .style(code_copy::headed_block_style())
                    .code_block_actions(|_, _, _| div());
                    let shown = h_scroll(id.clone(), div().w_full().whitespace_nowrap().child(shown)).into_any_element();
                    let block = SharedString::from(format!("diagram:{}:{ix}", self.copy.owner));
                    diagram_view::block(block, code, header, shown, self.copy.hold.clone(), window, cx)
                }
                View::Code { source, language, code } => {
                    // The block's own header would scroll away with a long line, so it is drawn over the scroll area.
                    let header = code_copy::header(&self.copy, format!("{ix}:0"), language, code, cx);
                    let view = links::markdown(
                        text_view(id.clone(), ix, source, passed, window, cx),
                        self.spec.clone(),
                        self.copy.clone(),
                        ix,
                        self.doors.clone(),
                    )
                    .style(code_copy::bare_block_style())
                    .code_block_actions(|_, _, _| div());
                    let scroll = h_scroll(id, div().w_full().whitespace_nowrap().child(view));
                    code_copy::card(cx)
                        .child(scroll)
                        // Held by both sides of the card, so the header is never wider than it.
                        .child(div().absolute().top_2().left_2().right_2().flex().justify_end().child(header))
                        .into_any_element()
                }
                View::Prose(text) => links::markdown(
                    text_view(id, ix, text, passed, window, cx),
                    self.spec.clone(),
                    self.copy.clone(),
                    ix,
                    self.doors.clone(),
                )
                .into_any_element(),
                View::Alert { kind, title, body } => {
                    let body = (!body.trim().is_empty()).then(|| {
                        links::markdown(
                            text_view(id, ix, body, passed, window, cx),
                            self.spec.clone(),
                            self.copy.clone(),
                            ix,
                            self.doors.clone(),
                        )
                        .into_any_element()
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
