//! Closable tabs in a title bar (FUG-496): what stands around the strip when it shares a row with other things.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, linear_color_stop, linear_gradient, Context, ElementId, Entity, SharedString, Window};
use gpui_component::h_flex;
use gpui_component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit_assets::IconName as Lucide;

use crate::closable_tabs::Strip;
use crate::controls::{icon_button, ButtonKind, ControlSize, CONTROL_H_COMPACT};
use crate::px;
use crate::theme::Tokens;

/// The narrowest a tab of a title bar gets, when its name is cut to fit.
pub(crate) const TAB_LEAST: f32 = 88.0;
/// What a tab takes beside its title, and about what one character of it takes: what a cut name is measured by.
pub(crate) const TAB_CHROME: f32 = 60.0;
pub(crate) const CHAR_W: f32 = 7.0;
/// How far an end of the strip fades where it goes on.
const FADE_W: f32 = 20.0;

/// Builds the menu of every tab.
pub type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// The button that lists every tab, for a strip that does not show them all.
pub(crate) struct AllTabs {
    pub label: SharedString,
    pub all: MenuBuilder,
}

/// `tabs`, `total` design pixels wide when there is room, with the fades and the button when there is not.
pub(crate) fn title_bar(
    id: ElementId,
    tabs: impl IntoElement,
    total: f32,
    strip: Entity<Strip>,
    all: AllTabs,
    window: &mut Window,
    cx: &mut gpui::App,
) -> impl IntoElement {
    let button_w = CONTROL_H_COMPACT + 2.0;
    let (scroll, was) = strip.read_with(cx, |strip, _| (strip.scroll.clone(), strip.overflows));
    let view = scroll.bounds().size.width.as_f32() / crate::scale();
    // The button takes room of its own, so the tabs have to fit without it before it goes.
    let room = if was { view + button_w } else { view };
    let overflows = view > 0.0 && total > room + 0.5;
    if overflows != was {
        strip.update(cx, |strip, _| strip.overflows = overflows);
        window.request_animation_frame();
    }
    let (offset, max) = (scroll.offset().x.as_f32(), scroll.max_offset().x.as_f32());
    let bg = Tokens::of(cx).canvas_bg;
    let fade = |angle: f32| {
        let ramp = linear_gradient(angle, linear_color_stop(bg, 0.0), linear_color_stop(bg.opacity(0.0), 1.0));
        div().absolute().top_0().bottom_0().w(px(FADE_W)).bg(ramp)
    };
    let strip = div()
        .relative()
        .min_w_0()
        .flex_initial()
        .w(px(total + if overflows { 0.0 } else { 0.5 }))
        .child(tabs)
        .children((overflows && offset < -0.5).then(|| fade(90.0).left_0()))
        .children((overflows && offset > 0.5 - max).then(|| fade(270.0).right_0()));
    let more = overflows.then(|| {
        let build = all.all;
        icon_button((id, "all"), ButtonKind::Ghost, Lucide::ChevronDown, all.label, ControlSize::Compact, cx, |_, _, _| {})
            .dropdown_menu(move |menu, window, cx| build(menu, window, cx))
    });
    h_flex().min_w_0().items_center().gap(px(2.0)).child(strip).children(more)
}
