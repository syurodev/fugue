//! A row that opens what it names, and can open it in a slot of its own (FUG-712): Ctrl+press (Cmd on macOS), or the
//! button that shows while the row is hovered or has the keyboard.

use gpui::prelude::*;
use gpui::{transparent_black, App, ClickEvent, Div, ElementId, Hsla, SharedString, Stateful};
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, RADIUS_SM};
use crate::widgets::{lucide, ICON_SM};

const SIZE: f32 = 24.0;
const WORDS: &str = "Open in new slot";

/// `pressable` (on a panel's `wash`) that says whether the press asked for a new slot.
pub fn pressable_apart(el: Stateful<Div>, wash: Hsla, on_press: impl Fn(bool, &mut App) + 'static, cx: &App) -> Stateful<Div> {
    let ring = Tokens::of(cx).row_cursor();
    el.cursor_pointer()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(transparent_black())
        .hover(|s| s.bg(wash))
        .tab_index(0)
        .focus_visible(move |s| s.bg(wash).border_color(ring))
        .on_click(move |event: &ClickEvent, _, cx| on_press(event.modifiers().secondary(cx), cx))
        .on_key_down(crate::keep_activation)
}

/// The button at the end of such a row, which is `.group(group)`. It is unseen until the row is hovered or the keyboard
/// is on the row (`lit`: the caller knows its row's focus) or on the button, and is there for Tab either way. The focus
/// of a card or a slot around the row does not show it.
pub fn new_slot_button(
    id: impl Into<ElementId>,
    (group, lit): (SharedString, bool),
    on_press: impl Fn(&mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::of(cx);
    let (ring, wash, ink) = (t.row_cursor(), t.fill_soft, t.icon_muted);
    gpui::div()
        .id(id)
        .flex_shrink_0()
        .size(px(SIZE))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(transparent_black())
        .text_color(ink)
        .tab_index(0)
        .opacity(if lit { 1.0 } else { 0.0 })
        .group_hover(group, |s| s.opacity(1.0))
        .hover(move |s| s.bg(wash))
        .focus_visible(move |s| s.opacity(1.0).border_color(ring))
        .tooltip(|window, cx| Tooltip::new(WORDS).build(window, cx))
        // The row under it is not pressed too.
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_press(cx);
        })
        .on_key_down(crate::keep_activation)
        .child(gpui::div().when(lit, |d| d.debug_selector(|| "new-slot-lit".into())).child(lucide(Lucide::Columns2, ICON_SM, cx)))
}
