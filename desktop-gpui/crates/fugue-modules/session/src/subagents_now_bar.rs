//! The pinned Now bar of an active subagent run (FUG-555).
//! Mirrors `desktop/src/renderer/modules/session/SubagentNowBar.tsx`.

use fugue_store::SubagentNowBar;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::px;
use ui_kit::{lucide, pill, running_dot, Tokens, ICON_SM, RADIUS_CARD, TEXT_SM};

/// The Now bar as the pinned strip of the slot's detail view: the bar over its divider.
pub fn now_bar(model: &SubagentNowBar, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let bar = now_bar_box(model, false, cx);
    div().flex_shrink_0().w_full().pb_2().border_b_1().border_color(t.border_subtle).child(bar).into_any_element()
}

/// Renders the current step and optional `+N running` pill of an active run. `on_card` is for the foot of a card,
/// where a fill alone sets it off and nothing has a border.
pub fn now_bar_box(model: &SubagentNowBar, on_card: bool, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let warning = model.warning;
    let bg = match (warning, on_card) {
        (true, _) => t.tone_warning.bg,
        (false, true) => t.panel_hover,
        (false, false) => t.surface_base,
    };
    let label_color = if warning { t.status_warning } else { t.fg_muted };
    let lead: AnyElement = if warning {
        div().flex_shrink_0().child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_warning)).into_any_element()
    } else {
        running_dot(cx).into_any_element()
    };
    let object = (!model.object.is_empty()).then(|| {
        div()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .font_family(cx.theme().mono_font_family.clone())
            .text_size(px(TEXT_SM))
            .text_color(t.fg)
            .child(SharedString::from(model.object.clone()))
    });
    let more =
        (model.more > 0 && !model.more_label.is_empty()).then(|| pill(model.more_label.clone(), t.tone_neutral.bg, t.tone_neutral.fg, cx));
    let tip = (!model.tooltip.is_empty()).then(|| SharedString::from(model.tooltip.clone()));

    let bar = h_flex()
        .id("subagent-now-bar")
        .min_h(px(32.0))
        .w_full()
        .px_3()
        .py_1()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_CARD))
        .when(!on_card, |el| el.border_1().border_color(t.border_subtle))
        .bg(bg)
        .when_some(tip, |el, tip| el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)))
        .child(lead)
        .child(
            div()
                .flex_shrink_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(TEXT_SM))
                .text_color(label_color)
                .child(SharedString::from(model.label.clone())),
        )
        .children(object)
        .children(more);

    bar.into_any_element()
}
