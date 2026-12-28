//! The action line under a message (FUG-551): the host's time with its full date in a tooltip, and an icon-only copy
//! button that turns into a check and the host's "Copied" for two seconds. Every word is the host's. The line is
//! always as tall as one compact control, so a row never changes height on hover. Its time is quiet at rest and its
//! icon dimmed; both go to full on hover of the message (group `group`) and while the keyboard focus is on them.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString};
use gpui_component::h_flex;
use gpui_component::live_region::LiveRegion;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{copy_source, has_actions, TranscriptMessageText, TranscriptRowRecord};
use ui_kit::{
    hover_caption, swap_icon_button, tabular_figures, ButtonKind, ControlSize, Tokens, ACTION_REST_OPACITY, LINE_CAPTION, TEXT_CAPTION,
};

use crate::trow::Ctx;
use ui_kit::px;

/// The name of the hover group of one message row: the whole message answers to the pointer, not only the line.
pub fn group_name(item_id: &str) -> SharedString {
    SharedString::from(format!("message:{item_id}"))
}

fn time(row: &TranscriptRowRecord, words: &TranscriptMessageText, group: &SharedString, cx: &App) -> Option<AnyElement> {
    if words.time_label.is_empty() {
        return None;
    }
    let id = ElementId::from(SharedString::from(format!("time:{}", row.item_id)));
    let tip = SharedString::from(if words.time_full.is_empty() { words.time_label.clone() } else { words.time_full.clone() });
    let caption = div()
        .id(id)
        .flex_shrink_0()
        .px_1()
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .font_features(tabular_figures())
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(words.time_label.clone());
    Some(hover_caption(caption, group.clone(), cx).into_any_element())
}

fn copy_button(
    row: &TranscriptRowRecord,
    words: &TranscriptMessageText,
    copied: bool,
    group: &SharedString,
    ctx: &Ctx,
    cx: &App,
) -> AnyElement {
    let label = if copied { &words.copied_label } else { &words.copy_label };
    // A host that sent no confirmation wording still gets the copy label as the accessible name.
    let name = if label.is_empty() { words.copy_label.clone() } else { label.clone() };
    let press = ctx.copy(&row.item_id);
    let id = ElementId::from(SharedString::from(format!("copy:{}", row.item_id)));
    swap_icon_button(id, ButtonKind::Ghost, (Lucide::Copy, Lucide::Check, copied), name, ControlSize::Compact, cx, move |_, _, cx| {
        press(cx)
    })
    .opacity(if copied { 1.0 } else { ACTION_REST_OPACITY })
    .group_hover(group.clone(), |s| s.opacity(1.0))
    .focus_visible(|s| s.opacity(1.0))
    .into_any_element()
}

/// The line under message `row`, or `None` when it would hold nothing: no state to tell, and the message streams or the
/// host sent neither a time nor a copy label. `end` right-aligns it under a user's bubble; `marks` are the message's
/// delivery states, in front of the time; `after` is what follows on the line (the footer of a reply). A narrow slot
/// wraps it.
pub fn line(
    row: &TranscriptRowRecord,
    ctx: &Ctx,
    end: bool,
    marks: Vec<AnyElement>,
    after: Option<AnyElement>,
    cx: &App,
) -> Option<AnyElement> {
    let item = ctx.state.item(&row.item_id)?;
    let words = item.message.as_deref().filter(|w| has_actions(w));
    if words.is_none() && marks.is_empty() {
        return None;
    }
    let group = group_name(&row.item_id);
    let held = ctx.state.text(&row.item_id).map(|t| &*t.body);
    let copied = ctx.is_copied(&row.item_id);
    let t = Tokens::of(cx);
    let button = words.filter(|w| copy_source(w, held).is_some()).map(|w| copy_button(row, w, copied, &group, ctx, cx));
    // A live region, so a screen reader announces "Copied" without moving the focus.
    let confirmation = words.filter(|w| copied && !w.copied_label.is_empty()).map(|words| {
        LiveRegion::new(SharedString::from(format!("copied:{}", row.item_id)), words.copied_label.clone())
            .flex_shrink_0()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_muted)
            .into_any_element()
    });
    Some(
        h_flex()
            .w_full()
            .min_h(px(ControlSize::Compact.height()))
            .flex_wrap()
            .gap_1()
            .items_center()
            .when(end, |el| el.justify_end())
            .children(marks)
            .children(words.and_then(|words| time(row, words, &group, cx)))
            .children(button)
            .children(confirmation)
            .children(after.map(|el| div().pl_2().min_w_0().child(el)))
            .into_any_element(),
    )
}
