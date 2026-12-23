//! The drawing of the caret menus (FUG-579): a small surface over the composer's box, in line with the `/` or `@` at the
//! caret, under the box when there is no room above, held inside the window. It never covers the box or its text. It fades in while rising a few points and leaves the same way; under reduced motion
//! it only fades. Filtering and the highlight do not animate. A closing menu takes no click and no key.

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, point, size, AnyElement, Bounds, BoxShadow, Context, MouseButton, MouseDownEvent, Pixels, SharedString, Window,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{MenuItem, MenuKind, MenuPick, MenuView};
use ui_kit::{menu_row, px, screen_px, MenuRow, Tokens, RADIUS_CARD, ROW_H, TEXT_CAPTION, TEXT_SM};

use crate::composer::Composer;

const WIDTH: f32 = 440.0;
const MAX_HEIGHT: f32 = 320.0;
/// The inset of the rows and the edge's width.
const PAD: f32 = 6.0;
const EDGE: f32 = 1.0;
/// The room the scrollbar takes at the right of a cut list.
const SCROLLBAR: f32 = 16.0;
/// A header or a group's heading, and the line of words.
const HEADING_H: f32 = 24.0;
const MESSAGE_H: f32 = 28.0;
/// How far from the composer's box, from the window's edges and from the title bar it stays.
const GAP: f32 = 6.0;
const MARGIN: f32 = 8.0;
const TOP_RESERVE: f32 = 48.0;
/// How far it rises as it appears.
const RISE: f32 = 6.0;

/// The height the rows of `view` need.
fn natural_height(view: &MenuView) -> f32 {
    let headings = usize::from(!view.header.is_empty()) + view.sections.iter().filter(|s| !s.label.is_empty()).count();
    let rows: usize = view.sections.iter().map(|s| s.items.len()).sum();
    let message = if view.message.is_empty() { 0.0 } else { MESSAGE_H };
    2.0 * (PAD + EDGE) + headings as f32 * HEADING_H + rows as f32 * ROW_H + message
}

/// Where a menu of natural height `height` stands for a sign at `caret` in the box `composer`, and whether that is above
/// the box. The side is chosen by the tallest menu there can be, so it does not change as the list is filtered.
fn place(caret: Bounds<Pixels>, composer: Bounds<Pixels>, viewport: gpui::Size<Pixels>, height: f32) -> (Bounds<Pixels>, bool) {
    let (margin, gap) = (px(MARGIN), px(GAP));
    let width = px(WIDTH).min(viewport.width - margin - margin);
    let above = composer.top() - gap - px(TOP_RESERVE);
    let below = viewport.height - composer.bottom() - gap - margin;
    let up = above >= px(MAX_HEIGHT) || above >= below;
    let height = px(height.min(MAX_HEIGHT)).min(if up { above } else { below }).max(screen_px(0.0));
    // The rows' text lines up with the sign it belongs to.
    let left = (caret.left() - px(PAD + EDGE + 8.0)).min(viewport.width - width - margin).max(margin);
    let top = if up { composer.top() - gap - height } else { composer.bottom() + gap };
    (Bounds::new(point(left, top), size(width, height)), up)
}

fn icon_of(kind: MenuKind, item: &MenuItem) -> Option<Lucide> {
    match (kind, &item.pick) {
        (MenuKind::Slash, _) => None,
        (_, MenuPick::Folder(_)) => Some(Lucide::Folder),
        _ => Some(Lucide::File),
    }
}

impl Composer {
    /// The menu over the window while it is open or closing.
    pub(crate) fn command_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let caret = self.menu.anchor.get();
        let open = self.menu_visible(window, cx) && caret.is_some();
        let u = self.menu.morph.progress(open, window, cx);
        if u <= 0.0 {
            return None;
        }
        let (caret, view) = (caret?, self.menu.state.view()?);
        let (bounds, up) = place(caret, self.panels.composer.get(), window.viewport_size(), natural_height(view));
        // A list cut at its height keeps its rows clear of the scrollbar.
        let cut = px(natural_height(view)) > bounds.size.height;
        let list = self.command_list(view, open, cut, cx);
        let t = Tokens::of(cx);
        let (surface, border, mut shade) = (t.surface_base, t.border_subtle, t.shadow);
        shade.a *= u;
        let lift = BoxShadow { color: shade, offset: point(px(0.0), px(8.0)), blur_radius: px(24.0), spread_radius: px(0.0), inset: false };
        let eased = 1.0 - (1.0 - u).powi(3);
        let travel = if cx.reduce_motion() { 0.0 } else { (1.0 - eased) * RISE };
        let top = bounds.top() + px(if up { travel } else { -travel });
        let composer = self.panels.composer.clone();
        let panel = div()
            .id("composer-command-menu")
            .absolute()
            .left(bounds.left())
            .top(top)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(border)
            .bg(surface)
            .shadow(vec![lift])
            .opacity(eased)
            .overflow_hidden()
            .when(open, |el| {
                el.occlude()
                    // The field keeps the keyboard.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        // A press in the composer's box moves the caret; the menu follows it.
                        if !composer.get().contains(&event.position) {
                            this.menu.state.dismiss();
                            cx.notify();
                        }
                    }))
            })
            .child(list)
            // A list cut at its height says so.
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.menu.scroll)));
        let viewport = window.viewport_size();
        let layer = div().relative().w(viewport.width).h(viewport.height).child(panel);
        Some(deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(2).into_any_element())
    }

    fn command_list(&self, view: &MenuView, open: bool, cut: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx).clone();
        let heading = |text: &str, size: f32, color| {
            let line = div().w_full().min_w_0().truncate().child(SharedString::from(text.to_owned()));
            div().h(px(HEADING_H)).flex_shrink_0().px_2().flex().items_center().text_size(px(size)).text_color(color).child(line)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        if !view.header.is_empty() {
            children.push(heading(&view.header, TEXT_SM, t.fg_muted).into_any_element());
        }
        let mut at = 0;
        let cursor = self.menu.state.cursor();
        for section in &view.sections {
            if !section.label.is_empty() {
                children.push(heading(&section.label, TEXT_CAPTION, t.fg_muted).into_any_element());
            }
            for item in &section.items {
                let row = MenuRow {
                    icon: icon_of(view.kind, item),
                    title: item.title.clone().into(),
                    detail: item.detail.clone().into(),
                    reason: item.reason.clone().into(),
                    enabled: !item.disabled,
                };
                let ix = at;
                let mut button = menu_row(("composer-command-row", ix), row, cursor == Some(ix), cx);
                // The vendor's whole line, which the row may cut.
                if open && view.kind == MenuKind::Slash && !item.detail.is_empty() {
                    button = button.tooltip(SharedString::from(item.detail.clone()));
                }
                let button = if open && !item.disabled {
                    button.on_click(cx.listener(move |this, _, window, cx| this.pick_command(ix, window, cx)))
                } else {
                    button
                };
                let holder = div().id(("composer-command-hold", ix)).w_full().flex_shrink_0().child(button).when(open, |el| {
                    el.on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.menu.state.hover(ix) {
                            cx.notify();
                        }
                    }))
                });
                children.push(holder.into_any_element());
                at += 1;
            }
        }
        if !view.message.is_empty() {
            let message = div().h(px(MESSAGE_H)).flex_shrink_0().px_2().flex().items_center().text_size(px(TEXT_SM)).text_color(t.fg_muted);
            children.push(message.child(SharedString::from(view.message.clone())).into_any_element());
        }
        v_flex()
            .id("composer-command-list")
            .size_full()
            .p(px(PAD))
            .when(cut, |el| el.pr(px(SCROLLBAR)))
            .overflow_y_scroll()
            .track_scroll(&self.menu.scroll)
            .children(children)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(screen_px(x), screen_px(y)), size(screen_px(1.0), screen_px(20.0)))
    }

    #[test]
    fn the_menu_stands_over_the_box_below_without_room_and_inside_the_window() {
        let viewport = size(screen_px(1200.0), screen_px(800.0));
        let in_box = |x: f32, top: f32| Bounds::new(point(screen_px(x), screen_px(top)), size(screen_px(600.0), screen_px(140.0)));
        // The caret on the last of several lines: the menu still ends above the box, in line with the sign.
        let (above, up) = place(rect(300.0, 760.0), in_box(200.0, 650.0), viewport, 200.0);
        assert!(up);
        assert_eq!((above.bottom(), above.left()), (screen_px(644.0), screen_px(285.0)));
        // Filtering shortens the list and keeps the side and the edge.
        assert_eq!(place(rect(300.0, 760.0), in_box(200.0, 650.0), viewport, 60.0).0.bottom(), screen_px(644.0));
        let (below, up) = place(rect(300.0, 110.0), in_box(200.0, 100.0), viewport, 200.0);
        assert!(!up);
        assert_eq!(below.top(), screen_px(246.0));
        // At the right edge and in a narrow window.
        assert_eq!(place(rect(1190.0, 700.0), in_box(600.0, 650.0), viewport, 200.0).0.right(), screen_px(1192.0));
        let narrow = size(screen_px(360.0), screen_px(800.0));
        let narrow = place(rect(200.0, 700.0), in_box(0.0, 650.0), narrow, 900.0).0;
        assert_eq!((narrow.left(), narrow.size.width, narrow.size.height), (screen_px(8.0), screen_px(344.0), screen_px(320.0)));
    }
}
