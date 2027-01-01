//! The measures of the transcript's rows (FUG-409): the reading column, the body line, the quiet line, the gaps
//! between rows, and the icon slot every quiet line starts with so that their leading edges align.

use gpui::prelude::*;
use gpui::{div, transparent_black, App, ClickEvent, Div, FontFeatures, Hsla, Stateful};
use gpui_kit_assets::IconName as Lucide;

use crate::px;
use crate::theme::{Tokens, RADIUS_SM};
use crate::widgets::{lucide, ICON_SM};

/// The width of the transcript column: prose, user bubbles and tool lines share it.
pub const COLUMN: f32 = 680.0;
/// The space kept at each side of the transcript and the composer.
pub const GUTTER: f32 = 20.0;
/// The widest the composer, and what sits directly above it (a stopped-session banner), may be.
pub const COMPOSER_MAX_W: f32 = 780.0;
/// The gap between a block above the composer and the composer.
pub const COMPOSER_GAP: f32 = 8.0;
/// The line height of message text.
pub const LINE_BODY: f32 = 20.0;
/// The line height of a caption under a message.
pub const LINE_CAPTION: f32 = 16.0;
/// The line height of small (12 px) text: a thought's body.
pub const LINE_SM: f32 = 18.0;
/// The height of one quiet line (a step, a group header, a thought).
pub const LINE_QUIET: f32 = 26.0;
/// The space above a message row, above a quiet row, and above a thought that follows work.
pub const GAP_MESSAGE: f32 = 16.0;
pub const GAP_QUIET: f32 = 6.0;
pub const GAP_THOUGHT: f32 = 4.0;
/// The opacity of the icon of a message's action line at rest (FUG-551). It is 70% because the icon is a graphic and
/// needs 3:1: `fg_muted` at 70% is 3.6:1 on the Light surface and 4.5:1 on the Dark one. Text is never dimmed.
pub const ACTION_REST_OPACITY: f32 = 0.7;
/// The diameter of the dot that marks a step in progress.
const DOT: f32 = 6.0;

/// The dot before a status: its shape says that a state wants a look, its colour which state.
pub fn status_dot(color: Hsla) -> Div {
    div().flex_shrink_0().size(px(DOT)).rounded_full().bg(color)
}

/// The dot that marks a step in progress.
pub fn running_dot(cx: &App) -> Div {
    status_dot(Tokens::of(cx).status_info)
}

/// The slot at the start of a quiet line: `icon`, or a dot in the info colour while the step runs (static, so it
/// needs no motion and reads the same with reduced motion).
pub fn icon_slot(icon: Lucide, running: bool, cx: &App) -> Div {
    let slot = div().flex_shrink_0().size(px(ICON_SM)).flex().items_center().justify_center();
    if running {
        slot.child(running_dot(cx))
    } else {
        slot.child(lucide(icon, ICON_SM, cx))
    }
}

/// A header or toggle that opens and closes what is under it: pointer, hover, a ring while it has the keyboard focus,
/// and Enter or Space to press it then.
pub fn pressable(el: Stateful<Div>, on_press: impl Fn(&mut App) + 'static, cx: &App) -> Stateful<Div> {
    washed(el, Tokens::of(cx).fill_soft, on_press, cx)
}

/// `pressable` on the fill of a panel or card, where the soft wash is too faint to be seen.
pub fn panel_pressable(el: Stateful<Div>, on_press: impl Fn(&mut App) + 'static, cx: &App) -> Stateful<Div> {
    washed(el, Tokens::of(cx).panel_hover, on_press, cx)
}

fn washed(el: Stateful<Div>, wash: Hsla, on_press: impl Fn(&mut App) + 'static, cx: &App) -> Stateful<Div> {
    washed_click(el, wash, move |_, cx| on_press(cx), cx)
}

/// `washed` for a row that looks at how it was pressed.
pub(crate) fn washed_click(el: Stateful<Div>, wash: Hsla, on_click: impl Fn(&ClickEvent, &mut App) + 'static, cx: &App) -> Stateful<Div> {
    let t = Tokens::of(cx);
    el.cursor_pointer()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(transparent_black())
        .hover(|s| s.bg(wash))
        .tab_index(0)
        .focus_visible(|s| s.bg(wash).border_color(t.row_cursor()))
        // GPUI clicks on the key's release for Enter and Space: the click is the one press.
        .on_click(move |event, _, cx| {
            if matches!(event, ClickEvent::Keyboard(_)) {
                crate::grow::keyboard_pressed(cx);
            }
            on_click(event, cx)
        })
        .on_key_down(keep_activation)
}

/// Keeps the Enter or Space that presses a focused element from what is around it. It presses nothing
/// itself: GPUI makes the click.
pub fn keep_activation(event: &gpui::KeyDownEvent, _: &mut gpui::Window, cx: &mut App) {
    let ks = &event.keystroke;
    if !ks.modifiers.modified() && matches!(ks.key.as_str(), "enter" | "space") {
        cx.stop_propagation();
    }
}

/// Digits of one width ("tnum"), so a clock or a ticking timer does not shift the text beside it.
pub fn tabular_figures() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// A small caption that is `fg_subtle` at rest and `fg_muted` while the message `group` is hovered (FUG-551). It is
/// not actionable, so it is not a Tab stop.
pub fn hover_caption(el: Stateful<Div>, group: impl Into<gpui::SharedString>, cx: &App) -> Stateful<Div> {
    let t = Tokens::of(cx);
    el.text_color(t.fg_subtle).group_hover(group, |s| s.text_color(t.fg_muted))
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
