//! A user or assistant message row (FUG-409): the text comes from the item reads, events and deltas the store holds,
//! the links from the host's annotations of the same revision, the footer from the host.

use gpui::prelude::*;
use gpui::{div, relative, AnyElement, App, SharedString};

use fugue_kit::{Tokens, RADIUS_MD, TEXT_BODY, TEXT_CAPTION};
use fugue_store::TranscriptRowRecord;

use crate::trow::Ctx;

/// The text of a message and, when it belongs to the same revision the host annotated, the spec that lists its links.
fn text_of(row: &TranscriptRowRecord, ctx: &Ctx) -> Option<(SharedString, Option<std::sync::Arc<fugue_store::TranscriptRowSpec>>)> {
    let item = ctx.state.item(&row.item_id)?;
    if item.spec.hidden {
        return None;
    }
    let shown = ctx.state.text(&row.item_id);
    let text = shown.map_or_else(|| SharedString::from("…"), |t| SharedString::from(t.body.to_string()));
    let annotated = shown.is_some_and(|t| t.revision == item.revision && !t.delta);
    Some((text, annotated.then(|| item.spec.clone())))
}

pub fn user(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let (text, _) = text_of(row, ctx)?;
    let t = Tokens::of(cx);
    Some(
        div()
            .w_full()
            .flex()
            .justify_end()
            .child(
                div()
                    .max_w(relative(0.8))
                    .px_3()
                    .py_2()
                    .rounded(gpui::px(RADIUS_MD))
                    .bg(t.fill_soft)
                    .text_size(gpui::px(TEXT_BODY))
                    .line_height(gpui::px(19.0))
                    .text_color(t.fg)
                    .child(text),
            )
            .into_any_element(),
    )
}

pub fn assistant(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let (text, spec) = text_of(row, ctx)?;
    let t = Tokens::of(cx);
    let body =
        div().w_full().min_w_0().text_size(gpui::px(TEXT_BODY)).line_height(gpui::px(20.0)).text_color(t.fg).child(crate::links::markdown(
            SharedString::from(format!("assistant:{}", row.item_id)),
            text,
            spec,
        ));
    let footer = (!row.footer.is_empty()).then(|| {
        div()
            .w_full()
            .pt_1()
            .text_size(gpui::px(TEXT_CAPTION))
            .line_height(gpui::px(16.0))
            .text_color(t.fg_subtle)
            .child(row.footer.clone())
    });
    Some(div().w_full().flex().flex_col().child(body).children(footer).into_any_element())
}
