//! Tabs that close (FUG-450): the File slot, the Teams dock, database results. The segment look of `tabs.rs`; every tab
//! is the same width, so the strip is steady and scrolls sideways when the tabs do not fit (`h_scroll.rs`).
//!
//! State is the caller's: the tabs given, the active key, and what to do on a `TabEvent`. On `Close` the caller drops the
//! tab and picks the next one with `active_after_close`. Ctrl/Cmd+W is the caller's to bind. A tab that comes or goes
//! opens or folds by width, at once under reduced motion; `id` names one strip, so give another id to another owner.
//!
//! Keys, with the strip focused: Left, Right, Home and End select; Delete and Backspace close; Shift+F10 and the Menu key
//! ask for the menu. A click selects, a middle click closes, a right click asks for the menu.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    div, point, App, ElementId, FocusHandle, FontWeight, KeyDownEvent, MouseButton, Pixels, Point, ScrollHandle, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::attachment::middle;
use crate::controls::CONTROL_H_COMPACT;
use crate::h_scroll::h_scroll;
use crate::morph::ease_in_out;
use crate::reveal::{content_alpha, shape_at, Retained};
use crate::tab_model::{rove, scroll_to_show, ClosableTab};
use crate::tabs::DARK_ACTIVE_BORDER_ALPHA;
use crate::theme::{Tokens, H_SCROLL_BAR_H, RADIUS_CONTROL, RADIUS_MD, RADIUS_SM, TEXT_SM};
use crate::widgets::ICON_SM;
use crate::{is_menu_key, px};

/// The width of one tab, the gap between two and the track's inset.
const TAB_W: f32 = 176.0;
const TAB_GAP: f32 = 2.0;
const TRACK_PAD: f32 = 3.0;
/// Characters of a title before it is cut in its middle.
const TITLE_MAX: usize = 19;
/// The square the close button and the unsaved dot share.
const MARK: f32 = 20.0;
const DOT: f32 = 8.0;

/// What the user asked of a tab, by its key.
#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    Select(SharedString),
    Close(SharedString),
    /// Its context menu, to be opened at `at` (window coordinates).
    Menu {
        key: SharedString,
        at: Point<Pixels>,
    },
}

type OnEvent = Rc<dyn Fn(&TabEvent, &mut Window, &mut App)>;

struct Strip {
    tabs: Retained<SharedString, ClosableTab>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// The active tab the strip last scrolled to show, and whether it still has to.
    shown: Option<SharedString>,
    follow: bool,
    mounted: bool,
}

#[derive(IntoElement)]
pub struct ClosableTabs {
    id: ElementId,
    tabs: Vec<ClosableTab>,
    active: Option<SharedString>,
    on_event: OnEvent,
}

pub fn closable_tabs(
    id: impl Into<ElementId>,
    tabs: Vec<ClosableTab>,
    active: Option<SharedString>,
    on_event: impl Fn(&TabEvent, &mut Window, &mut App) + 'static,
) -> ClosableTabs {
    ClosableTabs { id: id.into(), tabs, active, on_event: Rc::new(on_event) }
}

fn close_button(tab: &ClosableTab, group: SharedString, active: bool, live: bool, on_event: OnEvent, cx: &App) -> gpui::Div {
    let t = Tokens::of(cx);
    let (fg, muted) = (t.fg, t.fg_muted);
    let key = tab.key.clone();
    let name: SharedString =
        if tab.modified { format!("Close {}, unsaved changes", tab.title).into() } else { format!("Close {}", tab.title).into() };
    let close = Button::new(SharedString::from(format!("close-{}", tab.key)))
        .ghost()
        .size(px(MARK))
        .p_0()
        .rounded(px(RADIUS_SM))
        .tab_stop(false)
        .accessibility_label(name.clone())
        .tooltip(name)
        .child(Icon::new(Lucide::X).with_size(Size::Size(px(ICON_SM))).text_color(muted))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            // A tab that is folding away is closed already.
            if live {
                on_event(&TabEvent::Close(key.clone()), window, cx);
            }
        });
    // At rest: the dot of an unsaved tab, the button of the active one, nothing otherwise. Under the pointer: the button.
    let resting = active && !tab.modified;
    let button = div().when(!resting, |el| el.invisible().group_hover(group.clone(), |s| s.visible())).child(close);
    let dot = tab.modified.then(|| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .group_hover(group, |s| s.invisible())
            .child(div().size(px(DOT)).rounded_full().bg(fg))
    });
    div().relative().size(px(MARK)).flex_shrink_0().child(button).children(dot)
}

struct Face<'a> {
    tab: &'a ClosableTab,
    active: bool,
    ring: bool,
    /// False once it is closing: it takes no more input.
    live: bool,
    width: f32,
    alpha: f32,
    /// A context menu is open: the tab's hover label stays away.
    quiet: bool,
}

fn one_tab(face: Face, on_event: OnEvent, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let tab = face.tab;
    let group: SharedString = format!("tab-{}", tab.key).into();
    let ink = if face.active { t.fg } else { t.fg_muted };
    let (bg, edge) = match (face.active, cx.theme().mode.is_dark()) {
        (false, _) => (t.pill_border, t.pill_border),
        (true, true) => (t.fill_soft, t.fg.opacity(DARK_ACTIVE_BORDER_ALPHA)),
        (true, false) => (t.canvas_bg, t.border_subtle),
    };
    let edge = if face.ring { t.row_cursor() } else { edge };
    let spoken: SharedString = if tab.modified { format!("{}, unsaved changes", tab.title).into() } else { tab.title.clone() };
    let full = spoken.clone();
    let row = h_flex()
        .w(px(TAB_W))
        .h_full()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .pl(px(10.0))
        .pr(px(4.0))
        .opacity(face.alpha)
        .when_some(tab.icon, |el, icon| el.child(Icon::new(icon).with_size(Size::Size(px(ICON_SM))).text_color(ink).flex_shrink_0()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .child(middle(&tab.title, TITLE_MAX)),
        )
        .child(close_button(tab, group.clone(), face.active, face.live, on_event.clone(), cx));
    let (select, shut, menu) = (on_event.clone(), on_event.clone(), on_event);
    let (a, b, c) = (tab.key.clone(), tab.key.clone(), tab.key.clone());
    div()
        .id(ElementId::Name(tab.key.clone()))
        .group(group)
        .flex_shrink_0()
        .w(px(face.width))
        .h(px(CONTROL_H_COMPACT))
        .overflow_hidden()
        .rounded(px(RADIUS_CONTROL))
        .border_1()
        .border_color(edge)
        .bg(bg)
        .role(gpui::accesskit::Role::Tab)
        .aria_label(spoken)
        .aria_selected(face.active)
        .when(!face.active, |el| el.hover(|s| s.bg(Tokens::of(cx).fill_soft)))
        .when(!face.quiet, |el| el.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx)))
        .when(face.live, |el| {
            el.on_click(move |_, window, cx| select(&TabEvent::Select(a.clone()), window, cx))
                .on_mouse_up(MouseButton::Middle, move |_, window, cx| shut(&TabEvent::Close(b.clone()), window, cx))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    menu(&TabEvent::Menu { key: c.clone(), at: event.position }, window, cx)
                })
        })
        .child(row)
}

impl RenderOnce for ClosableTabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let strip = window.use_keyed_state(self.id.clone(), cx, |_, cx| Strip {
            tabs: Retained::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            shown: None,
            follow: false,
            mounted: false,
        });
        let still = cx.reduce_motion();
        let (active, tabs) = (self.active, self.tabs);
        let keys: Rc<Vec<SharedString>> = Rc::new(tabs.iter().map(|tab| tab.key.clone()).collect());
        let at = active.as_ref().and_then(|key| keys.iter().position(|k| k == key));
        let (drawn, scroll, focus) = strip.update(cx, |strip, cx| {
            let current = tabs.into_iter().map(|tab| (tab.key.clone(), tab)).collect();
            // The first tabs of a strip are already there; under reduced motion every change is.
            if still || !std::mem::replace(&mut strip.mounted, true) {
                strip.tabs.seed(current);
            } else {
                strip.tabs.update(current);
            }
            let drawn: Vec<(ClosableTab, bool, f32)> =
                strip.tabs.sample(window, cx).into_iter().map(|(held, u)| (held.value.clone(), held.present, u)).collect();
            if strip.shown != active {
                strip.shown = active.clone();
                strip.follow = true;
            }
            if strip.follow {
                let view = strip.scroll.bounds().size.width;
                // Where the active tab stands, with the widths of this frame.
                let mut left = TRACK_PAD;
                let mut settled = true;
                let mut found = None;
                for (tab, _, u) in &drawn {
                    let width = TAB_W * ease_in_out(shape_at(*u, cx));
                    settled &= *u >= 1.0;
                    if Some(&tab.key) == active.as_ref() {
                        found = Some((left, TAB_W));
                    }
                    left += width + TAB_GAP;
                }
                if view <= px(0.0) {
                    window.request_animation_frame();
                } else if let Some((left, width)) = found {
                    let offset = strip.scroll.offset();
                    let next = scroll_to_show(-offset.x.as_f32(), px(left).as_f32(), px(width).as_f32(), view.as_f32());
                    if next != -offset.x.as_f32() {
                        strip.scroll.set_offset(point(crate::screen_px(-next), offset.y));
                        window.request_animation_frame();
                    }
                    strip.follow = !settled;
                }
            }
            (drawn, strip.scroll.clone(), strip.focus.clone())
        });
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        let quiet = crate::overlays::menu_open(window, cx);
        let on_event = self.on_event;
        let items: Vec<_> = drawn
            .iter()
            .map(|(tab, present, u)| {
                let is_active = *present && Some(&tab.key) == active.as_ref();
                let face = Face {
                    tab,
                    active: is_active,
                    ring: is_active && ring,
                    live: *present,
                    width: TAB_W * ease_in_out(shape_at(*u, cx)),
                    alpha: content_alpha(*u, cx),
                    quiet,
                };
                one_tab(face, on_event.clone(), cx)
            })
            .collect();
        let t = Tokens::of(cx);
        // The room under the tabs is the scrollbar's, so the bar never lies over one.
        let track = h_flex().flex_none().gap(px(TAB_GAP)).p(px(TRACK_PAD)).pb(px(H_SCROLL_BAR_H)).children(items);
        let (keyed, menu_scroll) = (keys.clone(), scroll.clone());
        div()
            .id((self.id.clone(), "strip"))
            .role(gpui::accesskit::Role::TabList)
            .w_full()
            .min_w_0()
            .rounded(px(RADIUS_MD))
            .bg(t.fill_soft)
            .track_focus(&focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let Some(at) = at else { return };
                let key = keyed[at].clone();
                let what = if is_menu_key(event) {
                    let view = menu_scroll.bounds();
                    let left = px(TRACK_PAD + at as f32 * (TAB_W + TAB_GAP)) + menu_scroll.offset().x;
                    TabEvent::Menu { key, at: point(view.left() + left, view.top() + px(TRACK_PAD + CONTROL_H_COMPACT)) }
                } else if event.keystroke.modifiers.modified() {
                    return;
                } else if matches!(event.keystroke.key.as_str(), "delete" | "backspace") {
                    TabEvent::Close(key)
                } else {
                    let Some(to) = rove(&event.keystroke.key, at, keyed.len()) else { return };
                    TabEvent::Select(keyed[to].clone())
                };
                cx.stop_propagation();
                on_event(&what, window, cx);
            })
            .child(h_scroll(self.id, track).handle(scroll))
    }
}
