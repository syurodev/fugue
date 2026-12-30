//! Tabs that close (FUG-450): the File slot, the Teams dock, database results. The segment look of `tabs.rs`; a tab is
//! as wide as its title, within limits, and the strip scrolls sideways when the tabs do not fit (`h_scroll.rs`).
//!
//! State is the caller's: the tabs given in order, the active key, and what to do on a `TabEvent`. On `Close` the caller
//! drops the tab and goes back to the one used last (`TabHistory`). A `preview` tab is one the user only looks at: it
//! shows an eye, the next preview takes its place, and `Keep`, a first edit or a move makes it stay. Ctrl/Cmd+W is
//! the caller's to bind. A tab that comes or goes opens or folds by width, at once under reduced motion; `id` names one
//! strip, so give another id to another owner.
//!
//! Keys, with the strip focused: Left, Right, Home and End select; Ctrl+Shift+PageUp and PageDown move the tab; Enter
//! keeps a preview; Delete and Backspace close; Shift+F10 and the Menu key ask for the menu. A click selects, a double
//! click keeps a preview, a middle click closes, a right click asks for the menu, a drag moves the tab in its strip.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, point, App, ElementId, FocusHandle, KeyDownEvent, Pixels, Point, ScrollHandle, SharedString, Window};
use gpui_component::h_flex;

use crate::controls::CONTROL_H_COMPACT;
use crate::h_scroll::h_scroll;
use crate::morph::ease_in_out;
use crate::reveal::{content_alpha, shape_at, Retained};
use crate::tab_bar::{title_bar, AllTabs, MenuBuilder, TabWash, FADE_W, TAB_LEAST};
use crate::tab_face::{may_be_cut, one_tab, tab_width, title_chars, Face, TITLE_MAX};
use crate::tab_model::{clear_of_fades, rove, scroll_to_show, shift_to, ClosableTab};
use crate::theme::{Tokens, H_SCROLL_BAR_H, RADIUS_MD};
use crate::{is_menu_key, px};

/// The gap between two tabs and the track's inset.
const TAB_GAP: f32 = 2.0;
const TRACK_PAD: f32 = 3.0;

/// What the user asked of a tab, by its key.
#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    Select(SharedString),
    Close(SharedString),
    /// A preview tab is to stay.
    Keep(SharedString),
    /// Move the tab: take it out, then put it in at `to`.
    Move {
        key: SharedString,
        to: usize,
    },
    /// Its context menu, to be opened at `at` (window coordinates).
    Menu {
        key: SharedString,
        at: Point<Pixels>,
    },
}

pub(crate) type OnEvent = Rc<dyn Fn(&TabEvent, &mut Window, &mut App)>;

pub(crate) struct Strip {
    tabs: Retained<SharedString, ClosableTab>,
    pub(crate) scroll: ScrollHandle,
    focus: FocusHandle,
    /// The active tab the strip last scrolled to show, and whether it still has to.
    shown: Option<SharedString>,
    follow: bool,
    /// The room of the strip when last drawn, and the frames still to look at it again after it changed: the room is
    /// that of the frame before, and the button of a title bar takes some of it.
    view: Pixels,
    pub(crate) recheck: u8,
    /// The width last laid out for the strip of a title bar (`tab_bar.rs`).
    pub(crate) laid: Pixels,
    mounted: bool,
    /// The tabs of a title bar did not all fit when last drawn.
    pub(crate) overflows: bool,
}

/// A tab of this frame: how far it is open, and its width when it is.
struct Drawn {
    tab: ClosableTab,
    present: bool,
    u: f32,
    full: f32,
    chars: usize,
}

#[derive(IntoElement)]
pub struct ClosableTabs {
    id: ElementId,
    tabs: Vec<ClosableTab>,
    active: Option<SharedString>,
    on_event: OnEvent,
    bar: Option<AllTabs>,
}

pub fn closable_tabs(
    id: impl Into<ElementId>,
    tabs: Vec<ClosableTab>,
    active: Option<SharedString>,
    on_event: impl Fn(&TabEvent, &mut Window, &mut App) + 'static,
) -> ClosableTabs {
    ClosableTabs { id: id.into(), tabs, active, on_event: Rc::new(on_event), bar: None }
}

impl ClosableTabs {
    /// The strip in a title bar (`tab_bar.rs`): as wide as its tabs, with no track and no scrollbar. Where they do not
    /// fit, their ends fade and a button after them, named `label`, opens the menu that `all` builds.
    pub fn in_title_bar(mut self, label: impl Into<SharedString>, all: MenuBuilder) -> Self {
        let active = self.active.as_deref().unwrap_or_default();
        let listed = self.tabs.iter().fold(active.to_owned(), |listed, tab| {
            format!("{listed}\n{}\t{}\t{}", tab.key, tab.title, tab.detail.as_deref().unwrap_or_default())
        });
        self.bar = Some(AllTabs { label: label.into(), all, listed: listed.into() });
        self
    }
}

impl RenderOnce for ClosableTabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let strip = window.use_keyed_state(self.id.clone(), cx, |_, cx| Strip {
            tabs: Retained::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            shown: None,
            overflows: false,
            follow: false,
            view: px(0.0),
            recheck: 0,
            laid: px(0.0),
            mounted: false,
        });
        let still = cx.reduce_motion();
        let bar = self.bar;
        let titled = bar.is_some();
        let inset = if titled { 0.0 } else { TRACK_PAD };
        let (active, tabs) = (self.active, self.tabs);
        let keys: Rc<Vec<SharedString>> = Rc::new(tabs.iter().map(|tab| tab.key.clone()).collect());
        let at = active.as_ref().and_then(|key| keys.iter().position(|k| k == key));
        let preview = at.is_some_and(|at| tabs[at].preview);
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
            // No tab of a title bar is wider than the room there is, so the tab in view is always whole.
            let room = strip.scroll.bounds().size.width.as_f32() / crate::scale();
            let drawn: Vec<Drawn> = drawn
                .into_iter()
                .map(|(tab, present, u)| {
                    let natural = tab_width(&tab, titled, window, cx);
                    let full = if titled && room > 0.0 { natural.min(room.max(TAB_LEAST)) } else { natural };
                    let chars = if may_be_cut(full, natural) { title_chars(&tab, titled, full, window, cx) } else { TITLE_MAX };
                    Drawn { full, chars, tab, present, u }
                })
                .collect();
            if strip.shown != active {
                strip.shown = active.clone();
                strip.follow = true;
            }
            let view = strip.scroll.bounds().size.width;
            if strip.view != view {
                strip.view = view;
                strip.recheck = 2;
            }
            if strip.recheck > 0 {
                strip.recheck -= 1;
                strip.follow = true;
                window.request_animation_frame();
            }
            if strip.follow {
                // Where the active tab stands, with the widths of this frame.
                let mut left = inset;
                let mut settled = true;
                let mut found = None;
                for Drawn { tab, u, full, .. } in &drawn {
                    let width = full * ease_in_out(shape_at(*u, cx));
                    settled &= *u >= 1.0;
                    if Some(&tab.key) == active.as_ref() {
                        found = Some((left, *full, left > inset));
                    }
                    left += width + TAB_GAP;
                }
                if view <= px(0.0) {
                    window.request_animation_frame();
                } else if let Some((start, width, after_one)) = found {
                    let offset = strip.scroll.offset();
                    // `left` has passed every tab by now: one stands after the active one when it went further.
                    let neighbours = (after_one, start + width + TAB_GAP < left);
                    let (from, span) =
                        clear_of_fades(px(start).as_f32(), px(width).as_f32(), view.as_f32(), px(FADE_W).as_f32(), neighbours);
                    let next = scroll_to_show(-offset.x.as_f32(), from, span, view.as_f32());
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
        // Where the active tab starts once every tab is open, for the menu the keyboard asks for.
        let start = drawn.iter().filter(|d| d.present).take(at.unwrap_or(0)).fold(inset, |left, d| left + d.full + TAB_GAP);
        let mut places = 0..;
        let items: Vec<_> = drawn
            .iter()
            .map(|Drawn { tab, present, u, full, chars }| {
                let is_active = *present && Some(&tab.key) == active.as_ref();
                let face = Face {
                    strip: self.id.clone(),
                    tab,
                    place: if *present { places.next() } else { None },
                    active: is_active,
                    ring: is_active && ring,
                    full: *full,
                    width: full * ease_in_out(shape_at(*u, cx)),
                    alpha: content_alpha(*u, cx),
                    quiet,
                    chars: *chars,
                    washed: titled,
                };
                one_tab(face, on_event.clone(), cx)
            })
            .collect();
        let (keyed, menu_scroll) = (keys.clone(), scroll.clone());
        let on_key = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            let Some(at) = at else { return };
            let key = keyed[at].clone();
            let what = if is_menu_key(event) {
                let view = menu_scroll.bounds();
                let left = px(start) + menu_scroll.offset().x;
                TabEvent::Menu { key, at: point(view.left() + left, view.top() + px(TRACK_PAD + CONTROL_H_COMPACT)) }
            } else if let Some(to) = shift_to(&event.keystroke, at, keyed.len()) {
                TabEvent::Move { key, to }
            } else if event.keystroke.modifiers.modified() {
                return;
            } else if event.keystroke.key == "enter" && preview {
                TabEvent::Keep(key)
            } else if matches!(event.keystroke.key.as_str(), "delete" | "backspace") {
                TabEvent::Close(key)
            } else {
                let Some(to) = rove(&event.keystroke.key, at, keyed.len()) else { return };
                TabEvent::Select(keyed[to].clone())
            };
            cx.stop_propagation();
            on_event(&what, window, cx);
        };
        if let Some(all) = bar {
            let total = drawn.iter().map(|d: &Drawn| d.full * ease_in_out(shape_at(d.u, cx)) + TAB_GAP).sum::<f32>() - TAB_GAP;
            let before = drawn.iter().take_while(|d| !(d.present && Some(&d.tab.key) == active.as_ref()));
            let left = before.map(|d| d.full * ease_in_out(shape_at(d.u, cx)) + TAB_GAP).sum::<f32>();
            let in_view = drawn.iter().find(|d| d.present && Some(&d.tab.key) == active.as_ref());
            let width = in_view.map(|d| d.full * ease_in_out(shape_at(d.u, cx)));
            let held = drawn.iter().any(|d| !d.present);
            let wash = width.map(|width| TabWash { id: (self.id.clone(), "wash").into(), at: (left, width), held });
            let track = h_flex().relative().flex_none().gap(px(TAB_GAP)).children(wash).children(items);
            let tabs = div()
                .id((self.id.clone(), "strip"))
                .role(gpui::accesskit::Role::TabList)
                .min_w_0()
                .w_full()
                .track_focus(&focus)
                .on_key_down(on_key)
                .child(h_scroll(self.id.clone(), track).handle(scroll).bare());
            let front = width.map(|width| (left, left + width));
            return title_bar(self.id, tabs, (total, front), strip, all, window, cx).into_any_element();
        }
        let t = Tokens::of(cx);
        // The room under the tabs is the scrollbar's, so the bar never lies over one.
        let track = h_flex().flex_none().gap(px(TAB_GAP)).p(px(TRACK_PAD)).pb(px(H_SCROLL_BAR_H)).children(items);
        div()
            .id((self.id.clone(), "strip"))
            .role(gpui::accesskit::Role::TabList)
            .w_full()
            .min_w_0()
            .rounded(px(RADIUS_MD))
            .bg(t.fill_soft)
            .track_focus(&focus)
            .on_key_down(on_key)
            .child(h_scroll(self.id, track).handle(scroll))
            .into_any_element()
    }
}
