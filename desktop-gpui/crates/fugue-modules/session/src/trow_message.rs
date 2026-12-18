//! A user or assistant message row (FUG-409): the text comes from the item reads, events and deltas the store holds,
//! the links from the host's annotations of the same revision, the footer from the host.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, relative, AnyElement, App, SharedString};

use fugue_kit::{Tokens, LINE_BODY, LINE_CAPTION, RADIUS_MD, TEXT_BODY, TEXT_CAPTION};
use fugue_store::{TranscriptRowRecord, TranscriptRowSpec};

use crate::trow::Ctx;

/// What a message shows now: its text (with the spec that lists its links when it is the text of the annotated
/// revision), or a placeholder while the text is not here yet or the vault holds it back.
struct Shown {
    text: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    placeholder: bool,
    truncated: bool,
}

fn shown(row: &TranscriptRowRecord, ctx: &Ctx) -> Option<Shown> {
    let item = ctx.state.item(&row.item_id)?;
    if item.spec.hidden {
        return None;
    }
    let held = ctx.state.text(&row.item_id);
    let placeholder = held.is_none();
    let text = match held {
        Some(t) => SharedString::from(t.body.to_string()),
        None if ctx.state.locked() => SharedString::from("Locked. Unlock the vault to read this message."),
        None => SharedString::from("\u{2026}"),
    };
    let annotated = held.is_some_and(|t| t.revision == item.revision && !t.delta);
    Some(Shown { text, spec: annotated.then(|| item.spec.clone()), placeholder, truncated: held.is_some_and(|t| t.truncated) })
}

/// The note under a text the host or the client cut.
fn cut_note(shown: &Shown, cx: &App) -> Option<AnyElement> {
    // TODO(FUG-410): the host words this note.
    shown.truncated.then(|| {
        div()
            .w_full()
            .pt_1()
            .text_size(gpui::px(TEXT_CAPTION))
            .line_height(gpui::px(LINE_CAPTION))
            .text_color(Tokens::of(cx).fg_subtle)
            .child("Truncated")
            .into_any_element()
    })
}

pub fn user(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let shown = shown(row, ctx)?;
    let t = Tokens::of(cx);
    let color = if shown.placeholder { t.fg_subtle } else { t.fg };
    let bubble = div()
        .max_w(relative(0.8))
        .px_3()
        .py_2()
        .rounded(gpui::px(RADIUS_MD))
        .bg(t.fill_soft)
        .text_size(gpui::px(TEXT_BODY))
        .line_height(gpui::px(LINE_BODY))
        .text_color(color)
        .child(shown.text.clone());
    let note = cut_note(&shown, cx);
    Some(div().w_full().flex().flex_col().items_end().child(bubble).children(note).into_any_element())
}

pub fn assistant(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let shown = shown(row, ctx)?;
    let t = Tokens::of(cx);
    let content = if shown.placeholder {
        div().child(shown.text.clone()).text_color(t.fg_subtle).into_any_element()
    } else {
        crate::links::markdown(SharedString::from(format!("assistant:{}", row.item_id)), shown.text.clone(), shown.spec.clone())
            .into_any_element()
    };
    let body = div().w_full().min_w_0().text_size(gpui::px(TEXT_BODY)).line_height(gpui::px(LINE_BODY)).text_color(t.fg).child(content);
    let footer = (!row.footer.is_empty()).then(|| {
        div()
            .w_full()
            .pt_1()
            .text_size(gpui::px(TEXT_CAPTION))
            .line_height(gpui::px(LINE_CAPTION))
            .text_color(t.fg_subtle)
            .child(row.footer.clone())
    });
    Some(div().w_full().flex().flex_col().child(body).children(cut_note(&shown, cx)).children(footer).into_any_element())
}
