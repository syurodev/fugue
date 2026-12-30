//! Closable tabs in a title bar (FUG-496): what stands around the strip when it shares a row with other things.

use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{canvas, div, linear_color_stop, linear_gradient, App, Bounds, Context, ElementId, Entity, Pixels, SharedString, Window};
use gpui_component::h_flex;
use gpui_component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit_assets::IconName as Lucide;

use crate::appear::fade_time;
use crate::closable_tabs::Strip;
use crate::controls::{icon_button, ButtonKind, ControlSize, CONTROL_H_COMPACT};
use crate::morph::ease_in_out;
use crate::px;
use crate::tab_face::active_edge;
use crate::tab_model::fade_widths;
use crate::theme::{Tokens, RADIUS_CONTROL};

/// The narrowest a tab of a title bar gets, when its name is cut to fit: the close button and the ends of the name.
pub(crate) const TAB_LEAST: f32 = 56.0;
/// What a tab takes beside its title, and about what one character of it takes: what a cut name is measured by.
pub(crate) const TAB_CHROME: f32 = 44.0;
pub(crate) const CHAR_W: f32 = 7.0;
/// How far an end of the strip fades where it goes on.
pub(crate) const FADE_W: f32 = 20.0;

/// Builds the menu of every tab.
pub type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// The button that lists every tab, for a strip that does not show them all.
pub(crate) struct AllTabs {
    pub label: SharedString,
    pub all: MenuBuilder,
}

/// `tabs`, `total` design pixels wide when there is room, with the fades and the button when there is not. `front`
/// is where the tab in view starts and ends among them: no fade lies on it while it is whole.
pub(crate) fn title_bar(
    id: ElementId,
    tabs: impl IntoElement,
    (total, front): (f32, Option<(f32, f32)>),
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
        strip.update(cx, |strip, _| (strip.overflows, strip.recheck) = (overflows, 2));
        window.request_animation_frame();
    }
    let (offset, max) = (scroll.offset().x.as_f32(), scroll.max_offset().x.as_f32());
    let bg = Tokens::of(cx).canvas_bg;
    let scrolled = -offset / crate::scale();
    let (before, after) = fade_widths(front, scrolled, view, FADE_W);
    let fade = |angle: f32| {
        let ramp = linear_gradient(angle, linear_color_stop(bg, 0.0), linear_color_stop(bg.opacity(0.0), 1.0));
        div().absolute().top_0().bottom_0().bg(ramp)
    };
    let seen = strip.clone();
    let strip = div()
        .relative()
        .min_w_0()
        .flex_initial()
        .w(px(total + if overflows { 0.0 } else { 0.5 }))
        .child(tabs)
        .child(watch_width(seen))
        .children((overflows && offset < -0.5).then(|| fade(90.0).left_0().w(px(before))))
        .children((overflows && offset > 0.5 - max).then(|| fade(270.0).right_0().w(px(after))));
    let more = overflows.then(|| {
        let build = all.all;
        icon_button((id, "all"), ButtonKind::Ghost, Lucide::ChevronDown, all.label, ControlSize::Compact, cx, |_, _, _| {})
            .dropdown_menu(move |menu, window, cx| build(menu, window, cx))
    });
    h_flex().min_w_0().items_center().gap(px(2.0)).child(strip).children(more)
}

/// Draws nothing: it sees the width laid out for the strip. A render only knows the width of the frame before, so when
/// the slot grows or shrinks one more render brings the tab in view back.
fn watch_width(strip: Entity<Strip>) -> impl IntoElement {
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        if strip.read(cx).laid != bounds.size.width {
            strip.update(cx, |strip, _| (strip.laid, strip.recheck) = (bounds.size.width, 2));
            window.request_animation_frame();
        }
    };
    canvas(measure, |_, _, _, _| {}).absolute().inset_0()
}

/// Where the wash under the tab in view is on its way from and to, as left edge and width.
#[derive(Default)]
struct Wash {
    from: (f32, f32),
    to: Option<(f32, f32)>,
    since: Option<Instant>,
}

/// The fill of the tab in view, gliding to it from the tab that had it. Under reduced motion it is there at once, and
/// it asks for no frame once it has arrived.
#[derive(IntoElement)]
pub(crate) struct TabWash {
    pub id: ElementId,
    /// Left edge and width of the tab in view, in design pixels.
    pub at: (f32, f32),
}

impl RenderOnce for TabWash {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let wash = window.use_keyed_state(self.id, cx, |_, _| Wash::default());
        let (now, length, still) = (cx.background_executor().now(), fade_time(cx), cx.reduce_motion());
        let at = self.at;
        let ((left, width), moving) = wash.update(cx, |wash, _| {
            let shown = |wash: &Wash| {
                let to = wash.to.unwrap_or(at);
                let u = wash.since.map_or(1.0, |since| (now.duration_since(since).as_secs_f32() / length.as_secs_f32()).min(1.0));
                let u = ease_in_out(u);
                ((wash.from.0 + (to.0 - wash.from.0) * u, wash.from.1 + (to.1 - wash.from.1) * u), u < 1.0)
            };
            if wash.to != Some(at) {
                // It leaves from where it is now, so a second pick on the way turns it round without a jump.
                let travels = wash.to.is_some() && !still;
                (wash.from, wash.since) = if travels { (shown(wash).0, Some(now)) } else { (at, None) };
                wash.to = Some(at);
            }
            shown(wash)
        });
        if moving {
            window.request_animation_frame();
        }
        let (t, edge) = (Tokens::of(cx), active_edge(cx));
        let wash = div().absolute().top_0().bottom_0().left(px(left)).w(px(width)).rounded(px(RADIUS_CONTROL));
        wash.border_1().border_color(edge).bg(t.selected_wash)
    }
}
