//! How one closable tab is drawn and what it hears (`closable_tabs.rs` lays them out).

use gpui::prelude::*;
use gpui::{div, px as raw_px, App, Context, ElementId, FontWeight, Hsla, MouseButton, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, ActiveTheme as _, Icon, Sizable as _, Size};
use gpui_kit_assets::IconName as Lucide;

use crate::attachment::middle;
use crate::closable_tabs::{OnEvent, TabEvent};
use crate::controls::CONTROL_H_COMPACT;
use crate::measure::small_text_width;
use crate::px;
use crate::tab_model::ClosableTab;
use crate::tabs::DARK_ACTIVE_BORDER_ALPHA;
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_SM, TEXT_SM};
use crate::widgets::ICON_SM;

/// The narrowest and the widest a tab gets; between them it is as wide as its title.
const TAB_MIN_W: f32 = 88.0;
const TAB_MAX_W: f32 = 240.0;
const TAB_SWAP_MIN_W: f32 = 56.0;
const PAD_LEFT: f32 = 10.0;
const PAD_RIGHT: f32 = 4.0;
const GAP: f32 = 6.0;
/// Characters of a title before it is cut in its middle.
pub(crate) const TITLE_MAX: usize = 23;
/// The fewest a cut title keeps.
const TITLE_LEAST: usize = 4;
/// The square the close button and the unsaved dot share.
const MARK: f32 = 20.0;
const DOT: f32 = 8.0;

/// What stands before the title. A preview shows an eye: the bundled Inter has no italic to slant its title with.
fn sign(tab: &ClosableTab) -> Option<Lucide> {
    if tab.preview {
        Some(Lucide::Eye)
    } else {
        tab.icon
    }
}

/// In a title bar the close button takes the place of the tab's sign, on the tab in view and under the pointer: no
/// room is kept for it beside the title, and no width changes.
fn swaps(tab: &ClosableTab, titled: bool) -> bool {
    titled && sign(tab).is_some() && !tab.modified
}

/// What a tab takes beside its title.
fn chrome(tab: &ClosableTab, titled: bool) -> f32 {
    let icon = if sign(tab).is_some() { ICON_SM + GAP } else { 0.0 };
    let close = if swaps(tab, titled) { PAD_LEFT - PAD_RIGHT } else { GAP + MARK };
    // The borders, and one pixel so that rounding never cuts a title that fits.
    PAD_LEFT + icon + close + PAD_RIGHT + 3.0
}

fn title_width(title: &str, window: &Window, cx: &App) -> f32 {
    small_text_width(title, FontWeight::MEDIUM, window, cx)
}

/// The width of `tab` when it is open, in design pixels. `titled` is for a strip in a title bar.
pub(crate) fn tab_width(tab: &ClosableTab, titled: bool, window: &Window, cx: &App) -> f32 {
    let text = title_width(&middle(&tab.title, TITLE_MAX), window, cx);
    let least = if swaps(tab, titled) { TAB_SWAP_MIN_W } else { TAB_MIN_W };
    (chrome(tab, titled) + text).ceil().clamp(least, TAB_MAX_W)
}

/// The most characters of the title of `tab` that fit a tab `width` wide, the cut in the middle counted.
pub(crate) fn title_chars(tab: &ClosableTab, titled: bool, width: f32, window: &Window, cx: &App) -> usize {
    let room = width - chrome(tab, titled);
    let fits = |chars: &usize| title_width(&middle(&tab.title, *chars), window, cx) <= room;
    (TITLE_LEAST..=TITLE_MAX).rev().find(fits).unwrap_or(TITLE_LEAST)
}

/// Whether the title of a tab `full` wide has to be measured: it has less than its natural width, or its natural width
/// stops at the widest a tab gets.
pub(crate) fn may_be_cut(full: f32, natural: f32) -> bool {
    full < natural || natural >= TAB_MAX_W
}

/// A tab on its way to another place in its strip. It holds the strip, so that a tab of another one is not taken.
pub(crate) struct DraggedTab {
    strip: ElementId,
    key: SharedString,
    title: SharedString,
}

/// What follows the pointer.
struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        div()
            .px(px(PAD_LEFT))
            .h(px(CONTROL_H_COMPACT))
            .flex()
            .items_center()
            .rounded(px(RADIUS_CONTROL))
            .bg(t.panel_fill)
            .shadow_md()
            .opacity(0.9)
            .text_size(px(TEXT_SM))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.fg)
            .child(self.0.clone())
    }
}

pub(crate) struct Face<'a> {
    pub strip: ElementId,
    pub tab: &'a ClosableTab,
    /// Its place among the tabs that stay; `None` once it is closing and takes no more input.
    pub place: Option<usize>,
    pub active: bool,
    pub ring: bool,
    /// The width when open, and now.
    pub full: f32,
    pub width: f32,
    pub alpha: f32,
    /// The fill of the tab in view is drawn under the strip, so that it can glide (`tab_bar.rs`).
    pub washed: bool,
    /// The most characters of the title that are drawn.
    pub chars: usize,
    /// A context menu is open: the tab's hover label stays away.
    pub quiet: bool,
}

fn close_button(face: &Face, group: SharedString, on_event: OnEvent, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Tokens::of(cx);
    let (fg, muted) = (t.fg, t.fg_muted);
    let (tab, live) = (face.tab, face.place.is_some());
    let key = tab.key.clone();
    let name: SharedString =
        if tab.modified { format!("Close {}, unsaved changes", tab.title).into() } else { format!("Close {}", tab.title).into() };
    let mark: SharedString = format!("tab-mark-{}", tab.key).into();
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
    // An unsaved tab keeps its dot until the pointer is on the mark itself, so passing over a tab does not hide that it is
    // unsaved. Another tab shows the button when active or under the pointer.
    let button = div().map(|el| match (tab.modified, face.active) {
        (true, _) => el.invisible().group_hover(mark.clone(), |s| s.visible()),
        (false, false) => el.invisible().group_hover(group, |s| s.visible()),
        (false, true) => el,
    });
    let dot = tab.modified.then(|| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .group_hover(mark.clone(), |s| s.invisible())
            .child(div().size(px(DOT)).rounded_full().bg(fg))
    });
    div().id(mark.clone()).group(mark).relative().size(px(MARK)).flex_shrink_0().child(button.child(close)).children(dot)
}

/// The outline of the tab in view.
pub(crate) fn active_edge(cx: &App) -> Hsla {
    let t = Tokens::of(cx);
    if cx.theme().mode.is_dark() {
        t.fg.opacity(DARK_ACTIVE_BORDER_ALPHA)
    } else {
        t.border_subtle
    }
}

pub(crate) fn one_tab(face: Face, on_event: OnEvent, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let tab = face.tab;
    let group: SharedString = format!("tab-{}", tab.key).into();
    let ink = if face.active { t.fg } else { t.fg_muted };
    let (bg, edge) = match (face.active, cx.theme().mode.is_dark()) {
        (false, _) => (t.pill_border, t.pill_border),
        (true, true) => (t.fill_soft, active_edge(cx)),
        (true, false) => (t.canvas_bg, active_edge(cx)),
    };
    // Where the fill glides under the strip, the outline glides with it.
    let glides = face.washed && face.active;
    let (bg, edge) = if glides { (gpui::transparent_black(), gpui::transparent_black()) } else { (bg, edge) };
    let edge = if face.ring { t.row_cursor() } else { edge };
    let (hover, landing, landing_edge) = (t.fill_soft, t.selected_wash, t.row_cursor());
    let mut spoken = tab.detail.as_ref().unwrap_or(&tab.title).to_string();
    for (on, words) in [(tab.preview, ", preview"), (tab.modified, ", unsaved changes")] {
        if on {
            spoken.push_str(words);
        }
    }
    let spoken = SharedString::from(spoken);
    let label = spoken.clone();
    let swap = swaps(tab, face.washed);
    let row = h_flex()
        // The room inside the borders.
        .w(px(face.full) - raw_px(2.0))
        .h_full()
        .flex_shrink_0()
        .items_center()
        .gap(px(GAP))
        .pl(px(PAD_LEFT))
        .pr(px(if swap { PAD_LEFT } else { PAD_RIGHT }))
        .opacity(face.alpha)
        .when_some(sign(tab), |el, icon| {
            let mark = Icon::new(icon).with_size(Size::Size(px(ICON_SM))).text_color(ink);
            if !swap {
                return el.child(mark.flex_shrink_0());
            }
            // The button is larger than the sign, and lies centred over it.
            let out = (ICON_SM - MARK) / 2.0;
            let close = close_button(&face, group.clone(), on_event.clone(), cx).absolute().top(px(out)).left(px(out));
            let icon =
                div().when(face.active, |el| el.invisible()).when(!face.active, |el| el.group_hover(group.clone(), |s| s.invisible()));
            let icon = icon.child(mark);
            el.child(div().relative().size(px(ICON_SM)).flex_shrink_0().child(icon).child(close))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                // Cut once, in its middle: a second cut at the end would add a second ellipsis.
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(TEXT_SM))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .child(middle(&tab.title, face.chars)),
        )
        .when(!swap, |el| el.child(close_button(&face, group.clone(), on_event.clone(), cx)));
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
        .when(!face.active, |el| el.hover(|s| s.bg(hover)))
        .when(!face.quiet, |el| el.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx)))
        .when_some(face.place, |el, place| {
            let (select, shut, menu, drop) = (on_event.clone(), on_event.clone(), on_event.clone(), on_event);
            let (a, b, c) = (tab.key.clone(), tab.key.clone(), tab.key.clone());
            let preview = tab.preview;
            let (over, taken) = (face.strip.clone(), face.strip.clone());
            let own = tab.key.clone();
            el.on_click(move |event, window, cx| {
                let what = if preview && event.click_count() == 2 { TabEvent::Keep(a.clone()) } else { TabEvent::Select(a.clone()) };
                select(&what, window, cx);
            })
            .on_mouse_up(MouseButton::Middle, move |_, window, cx| shut(&TabEvent::Close(b.clone()), window, cx))
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                menu(&TabEvent::Menu { key: c.clone(), at: event.position }, window, cx)
            })
            .on_drag(DraggedTab { strip: face.strip, key: tab.key.clone(), title: tab.title.clone() }, |dragged, _, _, cx| {
                cx.new(|_| Ghost(middle(&dragged.title, TITLE_MAX).into()))
            })
            .drag_over::<DraggedTab>(move |style, dragged, _, _| {
                if dragged.strip == over && dragged.key != own {
                    style.bg(landing).border_color(landing_edge)
                } else {
                    style
                }
            })
            .on_drop(move |dragged: &DraggedTab, window, cx| {
                if dragged.strip == taken {
                    drop(&TabEvent::Move { key: dragged.key.clone(), to: place }, window, cx);
                }
            })
        })
        .child(row)
}

#[cfg(test)]
mod tests {
    use super::{may_be_cut, TAB_MAX_W};

    #[test]
    fn a_title_that_stops_at_the_widest_tab_is_cut_in_its_middle() {
        assert!(may_be_cut(TAB_MAX_W, TAB_MAX_W) && may_be_cut(100.0, 120.0));
        assert!(!may_be_cut(120.0, 120.0));
    }
}
