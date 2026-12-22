//! The prompts the host holds while a turn runs (FUG-414): a small list above the composer, each with its own cancel, and a
//! Cancel all. The host keeps the queue and sends the next prompt when the turn ends; this only draws it and hands the
//! gestures back. A prompt is shown by the host's one-line preview, never its whole text. When the host dropped prompts without
//! sending them, or a cancel found nothing to drop, the host's own line shows above the list.

use fugue_store::ComposerStore;
use gpui::prelude::*;
use gpui::{div, App, Entity, IntoElement};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::px;
use ui_kit::{button, icon_button, lucide, ButtonKind, ControlSize, Tokens, ICON_SM, RADIUS_ROW, TEXT_SM};

/// The list and the host's notice, or nothing while the host holds no prompt and has nothing to say.
pub(crate) fn queue_list(store: &Entity<ComposerStore>, cx: &App) -> Option<gpui::AnyElement> {
    let state = store.read(cx).state();
    let (queue, busy) = (state.queue(), state.busy());
    let notice = state.queue_notice();
    if queue.is_empty() && notice.is_none() {
        return None;
    }
    let max = state.host().map_or(0, |h| h.queue_max);
    let t = Tokens::of(cx);
    let notice_row = notice.map(|text| {
        let dismiss_store = store.clone();
        let row = h_flex()
            .id("composer-queue-notice")
            .gap_2()
            .items_center()
            .px(px(ControlSize::Default.padding_x()))
            .text_size(px(TEXT_SM))
            .text_color(t.fg_muted)
            .child(div().flex_shrink_0().child(lucide(Lucide::Info, ICON_SM, cx)))
            .child(div().flex_1().min_w_0().child(text.to_owned()));
        // With prompts held the only cancel is of prompts; the notice leaves when the user queues or cancels.
        if queue.is_empty() {
            row.child(
                icon_button(
                    "composer-queue-notice-dismiss",
                    ButtonKind::Ghost,
                    Lucide::X,
                    "Dismiss",
                    ControlSize::Default,
                    cx,
                    move |_, _, cx| dismiss_store.update(cx, |s, cx| s.cancel_all_prompts(cx)),
                )
                .disabled(busy),
            )
        } else {
            row
        }
    });
    if queue.is_empty() {
        return notice_row.map(IntoElement::into_any_element);
    }
    let all_store = store.clone();
    let head = h_flex()
        .items_center()
        .justify_between()
        .px(px(ControlSize::Default.padding_x()))
        .child(
            div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(format!("Queued {} of {max}, sent when the turn ends", queue.len())),
        )
        .child(
            button("composer-queue-cancel-all", "Cancel all", ButtonKind::Ghost, ControlSize::Default)
                .disabled(busy)
                .on_click(move |_, _, cx| all_store.update(cx, |s, cx| s.cancel_all_prompts(cx))),
        );
    let rows = queue.iter().enumerate().map(|(index, prompt)| {
        let (cancel_store, id) = (store.clone(), prompt.id.clone());
        h_flex()
            .id(("composer-queued", index))
            .gap_2()
            .items_center()
            .px(px(ControlSize::Default.padding_x()))
            .rounded(px(RADIUS_ROW))
            .text_size(px(TEXT_SM))
            .text_color(t.fg)
            .child(div().flex_shrink_0().text_color(t.fg_muted).child(lucide(Lucide::Clock, ICON_SM, cx)))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(prompt.preview.clone()))
            .child(
                icon_button(
                    ("composer-queued-cancel", index),
                    ButtonKind::Ghost,
                    Lucide::X,
                    "Cancel this message",
                    ControlSize::Default,
                    cx,
                    move |_, _, cx| cancel_store.update(cx, |s, cx| s.cancel_prompt(&id, cx)),
                )
                .disabled(busy),
            )
    });
    Some(v_flex().gap_1().children(notice_row).child(head).children(rows).into_any_element())
}
