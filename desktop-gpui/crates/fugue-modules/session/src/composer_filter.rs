//! The header of a filtered panel (FUG-607): the tabs, and at the right the filter. There is no search box: the filter
//! is a real text input with no face, so typing and an input method's composition reach it, and it shows what was typed
//! with a way to clear it.

use gpui::prelude::*;
use gpui::{div, App, Context, Div, Entity};
use gpui_component::h_flex;
use gpui_component::input::InputState;
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{filter_input, icon_button, px, ButtonKind, ControlSize, CONTROL_H_COMPACT, PANEL_PAD, PANEL_TAB_H};

use crate::composer::Composer;

/// The height of the header, and the room under it.
pub(crate) const HEADER_H: f32 = CONTROL_H_COMPACT;
pub(crate) const HEADER_GAP: f32 = 4.0;
/// The room of the filter while nothing is typed: what its hint needs.
const HINT_W: f32 = 108.0;

/// Whether the filter holds something, committed or being composed.
pub(crate) fn filtering(input: &Entity<InputState>, cx: &App) -> bool {
    let input = input.read(cx);
    !input.value().is_empty() || input.is_composing()
}

/// `quiet` hides the field until something is typed (the caret would be all there is to see); it still takes the keys.
pub(crate) fn filter_header(
    tabs: impl IntoElement,
    input: &Entity<InputState>,
    label: &'static str,
    quiet: bool,
    cx: &mut Context<Composer>,
) -> Div {
    let typed = filtering(input, cx);
    let clear = typed.then(|| {
        let input = input.clone();
        icon_button(
            "composer-filter-clear",
            ButtonKind::Ghost,
            Lucide::X,
            "Clear the filter",
            ControlSize::Compact,
            cx,
            move |_, window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_all("", window, cx);
                    input.focus(window, cx);
                });
            },
        )
        .w(px(PANEL_TAB_H))
        .h(px(PANEL_TAB_H))
        .flex_shrink_0()
    });
    // Quiet and empty, it takes no room from the tabs and still takes the keys.
    let hidden = quiet && !typed;
    let field = div()
        .map(|el| match (hidden, typed) {
            (true, _) => el.absolute().w(px(1.0)).opacity(0.0),
            (false, true) => el.ml_auto().flex_1().min_w(px(HINT_W / 2.0)),
            (false, false) => el.ml_auto().w(px(HINT_W)).min_w_0(),
        })
        .child(filter_input(input, label));
    h_flex()
        .w_full()
        .h(px(HEADER_H))
        .flex_shrink_0()
        .items_center()
        .mb(px(HEADER_GAP))
        .gap(px(PANEL_PAD / 2.0))
        .child(div().min_w_0().flex_shrink(1.0).child(tabs))
        .child(field)
        .children(clear)
}
