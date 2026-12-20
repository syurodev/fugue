//! Markdown with scrolling code blocks (FUG-441). The text is split at its top-level fences (`fences`): prose stays a
//! `links::markdown` view, and each fenced block is a view of its own, drawn without wrapping inside a horizontal scroll
//! area, so a long line is reached by scrolling the block and not cut or folded. Both pieces keep the host's link policy.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, AnyElement, ElementId, SharedString};

use crate::fences::{split, Part};
use crate::links;
use fugue_store::TranscriptRowSpec;
use ui_kit::h_scroll;

/// Gap between a block and the prose next to it, the same as between paragraphs.
const PART_GAP: f32 = 12.0;

pub fn markdown(id: impl Into<ElementId>, source: SharedString, spec: Option<Arc<TranscriptRowSpec>>) -> AnyElement {
    let id: ElementId = id.into();
    let parts = split(&source);
    if !parts.iter().any(|part| matches!(part, Part::Code(_))) {
        return links::markdown(id, source, spec).into_any_element();
    }
    let views = parts.into_iter().enumerate().map(|(ix, part)| {
        let key = (id.clone(), format!("part-{ix}"));
        match part {
            Part::Prose(text) => links::markdown(key, text.to_owned().into(), spec.clone()).into_any_element(),
            // `whitespace_nowrap` is inherited by the block's text, so its lines keep their length.
            Part::Code(text) => {
                let view = div().w_full().whitespace_nowrap().child(links::markdown(key.clone(), text.to_owned().into(), spec.clone()));
                h_scroll(key, view).into_any_element()
            }
        }
    });
    div().w_full().min_w_0().flex().flex_col().gap(gpui::px(PART_GAP)).children(views).into_any_element()
}
