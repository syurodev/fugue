//! Markdown with scrolling code blocks (FUG-441). The text is split at its top-level fences (`fences`): prose stays a
//! `links::markdown` view, and each fenced block is a view of its own, drawn without wrapping inside a horizontal scroll
//! area, so a long line is reached by scrolling the block and not cut or folded. Both pieces keep the host's link policy.
//!
//! Splitting has limits, because each part is parsed on its own: a link reference definition or a footnote in one part does
//! not resolve in another, an ordered list that continues after a fence restarts at its written number, and a fence inside a
//! raw HTML block is split out. Text selection does not run across parts.
//!
//! Prose is cut once more (`alerts.rs`): a GitHub alert becomes a callout (`md_alert.rs`) and display math its source in a code block.
//!
//! The first part keeps the view id a whole-text view has, so a text that gains its first fence mid-stream keeps its parsed
//! state and selection. The split is kept per item, so an unchanged text reuses the same part strings.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString, Window};

use crate::alerts::{self, Block};
use crate::fences::{split, Part};
use crate::links;
use crate::md_alert;
use fugue_store::TranscriptRowSpec;
use ui_kit::h_scroll;

/// Gap between a block and the prose next to it, the same as between paragraphs.
const PART_GAP: f32 = 12.0;

/// One part of a text, ready to draw.
#[derive(Clone)]
enum View {
    Prose(SharedString),
    Code(SharedString),
    Alert { kind: alerts::Kind, title: SharedString, body: SharedString },
}

/// The parts of one text; `None` when the text is plain prose, with no fence, alert or display math.
#[derive(Default)]
struct Split {
    source: Option<SharedString>,
    parts: Option<Vec<View>>,
}

fn views(source: &str) -> Vec<View> {
    let owned = |text: &str| SharedString::from(text.to_owned());
    let mut out = Vec::new();
    for part in split(source) {
        match part {
            Part::Code(text) => out.push(View::Code(owned(text))),
            Part::Prose(text) => out.extend(alerts::split(text).into_iter().map(|block| match block {
                Block::Prose(text) => View::Prose(owned(&text)),
                Block::Math(text) => View::Code(owned(&text)),
                Block::Alert { kind, title, body } => View::Alert { kind, title: owned(&title), body: owned(&body) },
            })),
        }
    }
    out
}

impl Split {
    fn refresh(&mut self, source: &SharedString) {
        if self.source.as_ref() == Some(source) {
            return;
        }
        let parts = views(source);
        self.parts = (!matches!(parts.as_slice(), [View::Prose(_)])).then_some(parts);
        self.source = Some(source.clone());
    }
}

#[derive(IntoElement)]
pub struct MdBlocks {
    id: ElementId,
    source: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
}

pub fn markdown(id: impl Into<ElementId>, source: SharedString, spec: Option<Arc<TranscriptRowSpec>>) -> MdBlocks {
    MdBlocks { id: id.into(), source, spec }
}

impl RenderOnce for MdBlocks {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state((self.id.clone(), "split"), cx, |_, _| Split::default());
        state.update(cx, |split, _| split.refresh(&self.source));
        let Some(parts) = state.read(cx).parts.clone() else {
            return links::markdown(self.id, self.source, self.spec).into_any_element();
        };
        let views = parts.into_iter().enumerate().map(|(ix, part)| {
            let id = self.id.clone();
            let view: AnyElement = match part {
                View::Code(text) => {
                    let inner = div().w_full().whitespace_nowrap().child(links::markdown(id.clone(), text, self.spec.clone()));
                    h_scroll(id, inner).into_any_element()
                }
                View::Prose(text) => links::markdown(id, text, self.spec.clone()).into_any_element(),
                View::Alert { kind, title, body } => md_alert::callout(id, kind, title, body, self.spec.clone(), cx),
            };
            // Part 0 sits at the path a whole-text view has; the others are told apart by their position.
            if ix == 0 {
                view
            } else {
                div().id(("part", ix)).w_full().child(view).into_any_element()
            }
        });
        div().w_full().min_w_0().flex().flex_col().gap(gpui::px(PART_GAP)).children(views).into_any_element()
    }
}
