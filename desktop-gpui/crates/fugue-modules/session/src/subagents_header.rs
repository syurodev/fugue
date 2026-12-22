//! Compact avatar-group trigger in the composer header that opens the Subagents slot (FUG-555).
//! Mirrors `desktop/src/renderer/modules/session/composer/SubagentsHeaderButton.tsx`.

use fugue_store::{SubagentRun, SubagentsStore};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Entity, FontWeight, SharedString};
use gpui_component::tooltip::Tooltip;
use gpui_component::h_flex;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{lucide, pressable, Tokens, RADIUS_SM, TEXT_CAPTION};
use ui_kit::px;

const AVATAR_SIZE: f32 = 22.0;
const AVATAR_OVERLAP: f32 = -6.0;
const DOT_SIZE: f32 = 7.0;
const MAX_AVATARS: usize = 3;

fn avatar_tone(tint: i32, t: &Tokens) -> (gpui::Hsla, gpui::Hsla) {
    match tint.rem_euclid(4) {
        0 => (t.tone_info.bg, t.tone_info.fg),
        1 => (t.tone_success.bg, t.tone_success.fg),
        2 => (t.tone_warning.bg, t.tone_warning.fg),
        _ => (t.tone_neutral.bg, t.tone_neutral.fg),
    }
}

fn avatar_circle(run: &SubagentRun, index: usize, t: &Tokens, cx: &App) -> AnyElement {
    let (bg, fg) = avatar_tone(run.avatar.tint, t);
    let initial = run.avatar.initial.clone();
    let status = run.avatar.status.as_str();
    let dot_color = match status {
        "active" => Some(t.status_info),
        "danger" => Some(t.status_danger),
        _ => None,
    };
    let face: AnyElement = if !initial.is_empty() {
        div()
            .text_size(px(TEXT_CAPTION))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .child(SharedString::from(initial))
            .into_any_element()
    } else {
        lucide(Lucide::Bot, 12.0, cx).into_any_element()
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(AVATAR_SIZE))
        .when(index > 0, |el| el.ml(px(AVATAR_OVERLAP)))
        .rounded_full()
        .border_1()
        .border_color(t.surface_base)
        .bg(t.surface_base)
        .child(div().size_full().rounded_full().bg(bg).flex().items_center().justify_center().child(face))
        .when_some(dot_color, |el, color| {
            el.child(
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(DOT_SIZE))
                    .rounded_full()
                    .border_1()
                    .border_color(t.surface_base)
                    .bg(color),
            )
        })
        .into_any_element()
}

/// Renders the compact avatar-group trigger for the composer header when the session has subagents.
pub fn subagents_header_button(
    subagents: &Entity<SubagentsStore>,
    on_open: impl Fn(&mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let store = subagents.read(cx);
    let list = store.state().list();
    if list.total <= 0 {
        return None;
    }
    let t = Tokens::of(cx);
    let ordered = store.state().ordered_runs();
    let shown: Vec<AnyElement> = ordered
        .iter()
        .take(MAX_AVATARS)
        .enumerate()
        .map(|(ix, run)| avatar_circle(run, ix, t, cx))
        .collect();
    let overflow = if list.overflow > 0 && !list.overflow_label.is_empty() {
        Some(
            div()
                .flex_shrink_0()
                .ml(px(AVATAR_OVERLAP))
                .h(px(AVATAR_SIZE))
                .min_w(px(AVATAR_SIZE))
                .px_1()
                .rounded_full()
                .border_1()
                .border_color(t.surface_base)
                .bg(t.tone_neutral.bg)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(TEXT_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.tone_neutral.fg)
                .child(SharedString::from(list.overflow_label.clone())),
        )
    } else {
        None
    };
    let label = if !list.aria_label.is_empty() {
        SharedString::from(list.aria_label.clone())
    } else {
        SharedString::from(list.headline.clone())
    };
    let tip = if !list.tooltip.is_empty() {
        SharedString::from(list.tooltip.clone())
    } else {
        label.clone()
    };
    let trigger = h_flex()
        .id("composer-subagents-button")
        .min_h(px(28.0))
        .px_1()
        .gap_1()
        .items_center()
        .rounded(px(RADIUS_SM))
        .aria_label(label)
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .children(shown)
        .children(overflow);
    Some(pressable(trigger, on_open, cx).into_any_element())
}
