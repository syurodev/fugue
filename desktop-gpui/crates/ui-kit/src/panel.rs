//! What the composer's panels are made of (FUG-607): one row style, text tabs, a text action, the quiet filter field
//! and the split bar. A panel has no border; its rows are washed with `panel_hover` under the pointer and under the
//! arrows. Sizes and radii are here and in the theme, never in a module.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, point, relative, App, BoxShadow, ElementId, Entity, Hsla, SharedString, Window};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, Disableable as _};

use crate::controls::{text_input, ControlSize};
use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL, TEXT_BODY};

/// The inset of a panel: its radius less the radius of its rows.
pub const PANEL_PAD: f32 = 6.0;
/// The inset of a row's words from its edges.
pub const PANEL_INSET: f32 = 10.0;
pub const PANEL_GAP: f32 = 10.0;
/// A row of one line, of two lines, and a group's heading.
pub const PANEL_ROW_H: f32 = 34.0;
pub const PANEL_ROW2_H: f32 = 46.0;
pub const PANEL_LABEL_H: f32 = 28.0;
/// The tabs and the text actions: the smallest target.
pub const PANEL_TAB_H: f32 = 28.0;

/// What a control's focus ring needs around it.
const RING_ROOM: f32 = 3.0;

/// For a scrolled list of controls: the list clips a little further out than its rows stand, so a focus ring is whole.
/// The margin and the padding cancel, so nothing moves.
pub fn ring_room<E: Styled>(list: E) -> E {
    list.m(px(-RING_ROOM)).p(px(RING_ROOM))
}

const _: () = assert!(crate::theme::RADIUS_PANEL - PANEL_PAD == RADIUS_CONTROL);

/// The soft drop shadow of a floating panel or card, `shown` of the way there.
pub fn panel_shadow(shown: f32, cx: &App) -> BoxShadow {
    let mut shade = Tokens::of(cx).shadow;
    shade.a *= shown;
    BoxShadow { color: shade, offset: point(px(0.0), px(8.0)), blur_radius: px(24.0), spread_radius: px(0.0), inset: false }
}

fn washed(button: Button, ink: Hsla, wash: Hsla, cx: &App) -> Button {
    button.custom(ButtonCustomVariant::new(cx).foreground(ink).hover(wash).active(wash))
}

/// A row of a panel: the caller's face at a fixed height. A button, so it takes Tab, Enter and Space; `cursor` washes
/// the row the arrows stand on. `spoken` is its accessible name.
pub fn panel_row(
    id: impl Into<ElementId>,
    spoken: impl Into<SharedString>,
    height: f32,
    cursor: bool,
    enabled: bool,
    face: impl IntoElement,
    cx: &App,
) -> Button {
    let t = Tokens::of(cx);
    washed(Button::new(id), t.fg, t.panel_hover, cx)
        .w_full()
        .h(px(height))
        .flex_shrink_0()
        .px(px(PANEL_INSET))
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(spoken)
        .disabled(!enabled)
        .when(cursor, |el| el.bg(t.panel_hover))
        .child(div().w_full().min_w_0().text_size(px(TEXT_BODY)).child(face))
}

/// One tab of `panel_tabs`.
pub struct PanelTab {
    pub label: SharedString,
    /// Why it cannot be picked, shown as a tooltip.
    pub off: Option<SharedString>,
}

/// Words on one line, the one shown washed.
pub fn panel_tabs(
    id: &'static str,
    tabs: Vec<PanelTab>,
    selected: Option<usize>,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::of(cx);
    let on_select = Rc::new(on_select);
    let items = tabs.into_iter().enumerate().map(|(ix, tab)| {
        let active = selected == Some(ix);
        let on_select = on_select.clone();
        let item = washed(Button::new((id, ix)), t.fg, t.panel_hover, cx)
            .h(px(PANEL_TAB_H))
            .px(px(PANEL_INSET))
            .rounded(px(RADIUS_CONTROL))
            .accessibility_label(tab.label.clone())
            .when(active, |el| el.bg(t.panel_hover))
            .child(div().truncate().text_size(px(TEXT_BODY)).text_color(if active { t.fg } else { t.fg_muted }).child(tab.label))
            .disabled(tab.off.is_some())
            .on_click(move |_, window, cx| on_select(ix, window, cx));
        let holder = div().id((id, ix)).min_w_0().when(tab.off.is_some(), |el| el.opacity(0.6));
        match tab.off {
            Some(why) => holder.tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)).child(item),
            None => holder.child(item),
        }
    });
    h_flex().min_w_0().gap(px(2.0)).children(items)
}

/// An action written as words in the link colour, such as "Sign in".
pub fn text_action(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Button {
    let t = Tokens::of(cx);
    let label: SharedString = label.into();
    washed(Button::new(id), t.tone_info.fg, t.panel_hover, cx)
        .h(px(PANEL_TAB_H))
        .flex_shrink_0()
        .px(px(PANEL_INSET))
        .rounded(px(RADIUS_CONTROL))
        .accessibility_label(label.clone())
        .child(div().text_size(px(TEXT_BODY)).text_color(t.tone_info.fg).child(label))
}

/// The field a panel's filter is typed into: no box and no edge, only the words and the caret. It is a real text input,
/// so an input method composes into it. `label` is its accessible name: it may stand empty and unseen, with no hint.
pub fn filter_input(state: &Entity<InputState>, label: impl Into<SharedString>) -> Input {
    text_input(state, ControlSize::Compact).appearance(false).bordered(false).aria_label(label)
}

/// A thin bar cut into parts: each `(share of the whole, colour)`, over a track, with a tick at `marker` (0 for none).
pub fn split_bar(parts: &[(f32, Hsla)], marker: f32, label: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let segments = parts.iter().map(|(share, color)| div().h_full().w(relative(*share)).min_w(px(2.0)).bg(*color));
    let bar = h_flex().w_full().h(px(6.0)).gap(px(2.0)).rounded_full().overflow_hidden().bg(t.panel_hover).children(segments);
    let tick = (marker > 0.0 && marker < 1.0)
        .then(|| div().absolute().top(px(-3.0)).h(px(12.0)).w(px(2.0)).left(relative(marker)).rounded_full().bg(t.fg_muted));
    div().id("split-bar").relative().w_full().aria_label(label.into()).child(bar).children(tick)
}
