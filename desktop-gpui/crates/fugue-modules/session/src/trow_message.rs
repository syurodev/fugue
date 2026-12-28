//! A user or assistant message row (FUG-409, FUG-410): the text comes from the window the host sent (or a delta, an
//! event or the read of a "Show more"), the links from the host's annotations of the same revision, and every word
//! besides the text from the host.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, relative, AnyElement, App, ElementId, SharedString};

use fugue_store::{TranscriptRowRecord, TranscriptRowSpec};
use ui_kit::{plain_text, pressable, Tokens, LINE_BODY, LINE_CAPTION, RADIUS_MD, TEXT_BODY, TEXT_CAPTION};

use crate::code_copy::CodeCopy;
use crate::trow::Ctx;
use crate::{trow_actions, trow_bubble, trow_delivery};
use ui_kit::px;

/// What a message shows now: its text (with the spec that lists its links when it is the text of the annotated
/// revision), or the host's placeholder while the text is not here yet or the vault holds it back. Every word
/// besides the text is the host's: the note under a cut text, the "Show more" label and the placeholder.
pub(crate) struct Shown {
    pub(crate) text: SharedString,
    spec: Option<Arc<TranscriptRowSpec>>,
    pub(crate) placeholder: bool,
    /// The note under a text that is cut.
    note: Option<SharedString>,
    /// The label of the control that reads the rest, when there is more to read.
    more: Option<SharedString>,
}

pub(crate) fn shown(row: &TranscriptRowRecord, ctx: &Ctx) -> Option<Shown> {
    let item = ctx.state.item(&row.item_id)?;
    if item.spec.hidden {
        return None;
    }
    let words = item.message.as_deref();
    let held = ctx.state.text(&row.item_id);
    let placeholder = held.is_none();
    let text = match held {
        // The same allocation on every frame, which the Kit's `TextView` recognises without comparing the text.
        Some(t) => SharedString::from(t.body.clone()),
        None => SharedString::from(words.map(|m| m.placeholder.clone()).unwrap_or_default()),
    };
    let annotated = held.is_some_and(|t| t.revision == item.revision && !t.delta);
    let cut = held.is_some_and(|t| t.truncated);
    let note = words.filter(|m| cut && !m.note.is_empty()).map(|m| SharedString::from(m.note.clone()));
    let more = words
        .filter(|m| cut && !m.show_more_label.is_empty() && item.sequence > 0 && held.is_some_and(|t| !t.full))
        .map(|m| SharedString::from(m.show_more_label.clone()));
    Some(Shown { text, spec: annotated.then(|| item.spec.clone()), placeholder, note, more })
}

/// The note under a text the host or the client cut, and the control that reads the rest.
pub(crate) fn cut_note(shown: &Shown, row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    if shown.note.is_none() && shown.more.is_none() {
        return None;
    }
    let t = Tokens::of(cx);
    let more = shown.more.clone().map(|label| {
        let id = ElementId::from(SharedString::from(format!("more:{}", row.item_id)));
        pressable(div().id(id).px_1().text_color(t.fg_muted).child(label), ctx.show_more(&row.item_id), cx)
    });
    Some(
        div()
            .w_full()
            .pt_1()
            .flex()
            .gap_2()
            .items_center()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_subtle)
            .children(shown.note.clone())
            .children(more)
            .into_any_element(),
    )
}

pub fn user(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let shown = shown(row, ctx)?;
    let item = ctx.state.item(&row.item_id)?;
    let t = Tokens::of(cx);
    let color = if shown.placeholder { t.fg_subtle } else { t.fg };
    let origin = (!item.spec.origin_label.is_empty()).then(|| {
        div()
            .pb_1()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_muted)
            .child(SharedString::from(item.spec.origin_label.clone()))
    });
    let bubble = div()
        .max_w(relative(0.8))
        .px_3()
        .py_2()
        .rounded(px(RADIUS_MD))
        .text_size(px(TEXT_BODY))
        .line_height(px(LINE_BODY))
        .text_color(color)
        .child(plain_text(SharedString::from(format!("user-text:{}", row.item_id)), shown.text.clone()));
    let files = crate::trow_attach::attachments(&row.item_id, &item.spec.attachments, ctx);
    // A message of files alone has no empty bubble.
    let bubble = (shown.placeholder || !shown.text.is_empty() || files.is_none())
        .then(|| trow_bubble::filled(bubble, &row.item_id, trow_delivery::waits(&item.spec.chips), ctx, cx));
    let chips = crate::trow_plan::chips(&trow_delivery::pills(&item.spec.chips), &row.item_id, cx).map(|el| div().pt_1().child(el));
    let note = cut_note(&shown, row, ctx, cx);
    let marks = trow_delivery::marks(&item.spec.chips, &row.item_id, ctx, cx);
    let actions = trow_actions::line(row, ctx, true, marks, None, cx);
    Some(
        div()
            .id(SharedString::from(format!("message:{}", row.item_id)))
            .group(trow_actions::group_name(&row.item_id))
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .children(origin)
            .children(files)
            .children(bubble)
            .children(chips)
            .children(note)
            .children(actions)
            .into_any_element(),
    )
}

pub fn assistant(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> Option<AnyElement> {
    let shown = shown(row, ctx)?;
    let t = Tokens::of(cx);
    let content = if shown.placeholder {
        div().child(shown.text.clone()).text_color(t.fg_subtle).into_any_element()
    } else {
        let copied_label = ctx.state.item(&row.item_id).and_then(|i| i.message.as_ref()).map(|m| m.copied_label.clone());
        let copy = CodeCopy {
            transcript: ctx.this.clone(),
            hold: ctx.hold.clone(),
            owner: SharedString::from(row.item_id.clone()),
            copied_label: copied_label.unwrap_or_default().into(),
        };
        let id = SharedString::from(format!("assistant:{}", row.item_id));
        let mut md = crate::md_blocks::markdown(id, shown.text.clone(), shown.spec.clone(), copy);
        if let Some(notes) = shown.spec.as_ref().and_then(|s| s.annotations.as_ref()) {
            let local = notes
                .images
                .iter()
                .filter(|n| n.kind == "local" && !n.local_path.is_empty())
                .map(|n| (n.local_path.clone(), ctx.state.image_state_local(&n.local_path)))
                .collect();
            let remote = notes
                .images
                .iter()
                .filter(|n| n.kind == "remote" && n.allowed)
                .map(|n| (n.src.clone(), ctx.state.image_state_remote(&n.src)))
                .collect();
            md = md.with_images(crate::trow_images::ImageContext {
                item_id: SharedString::from(row.item_id.clone()),
                list: ctx.list(),
                local,
                remote,
            });
        }
        md.into_any_element()
    };
    let body = div().w_full().min_w_0().text_size(px(TEXT_BODY)).line_height(px(LINE_BODY)).text_color(t.fg).child(content);
    let footer_text =
        |t: &Tokens| div().text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_subtle).child(row.footer.clone());
    let footer = (!row.footer.is_empty()).then(|| footer_text(t).into_any_element());
    // What the host marks an answer with: "Cut off" goes in the action line, any other chip stays a pill.
    let chips = ctx.state.item(&row.item_id).map(|i| i.spec.chips.as_slice()).unwrap_or_default();
    let pills = crate::trow_plan::chips(&trow_delivery::pills(chips), &row.item_id, cx);
    let marks = trow_delivery::marks(chips, &row.item_id, ctx, cx);
    // The footer shares the action line when there is one, so the reply has a single line under it.
    let (actions, footer) = match trow_actions::line(row, ctx, false, marks, footer, cx) {
        Some(line) => (Some(line), None),
        None => (None, (!row.footer.is_empty()).then(|| div().w_full().pt_1().child(footer_text(t)).into_any_element())),
    };
    Some(
        div()
            .id(SharedString::from(format!("message:{}", row.item_id)))
            .group(trow_actions::group_name(&row.item_id))
            .w_full()
            .flex()
            .flex_col()
            .child(body)
            .children(cut_note(&shown, row, ctx, cx))
            .children(pills.map(|el| div().pt_1().child(el)))
            .children(actions)
            .children(footer)
            .into_any_element(),
    )
}
