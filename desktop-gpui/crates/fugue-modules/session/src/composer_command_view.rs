//! The drawing of the caret menus (FUG-579, FUG-607): a panel over the composer's box, in line with the `/` or `@` at
//! the caret, under the box when there is no room above, held inside the window. It never covers the box or its text.
//! It grows out of the sign and shrinks back into it (`popout.rs`); under reduced motion it only fades. Filtering and
//! the highlight do not animate. A closing menu takes no click and no key.

use gpui::prelude::*;
use gpui::{div, point, relative, size, AnyElement, Bounds, Context, MouseButton, MouseDownEvent, Pixels, SharedString, Window};
use gpui_component::scroll::Scrollbar;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{MenuItem, MenuKind, MenuPick, MenuView};
use ui_kit::{lucide, panel_row, px, screen_px, Tokens, ICON_SM, PANEL_GAP, PANEL_INSET, PANEL_LABEL_H, PANEL_PAD, PANEL_ROW_H, TEXT_SM};

use crate::composer::Composer;
use crate::popout::{grown, over_window};

const WIDTH: f32 = 480.0;
const MAX_HEIGHT: f32 = 320.0;
/// The room the scrollbar takes at the right of a cut list.
const SCROLLBAR: f32 = 16.0;
/// The line of words.
const MESSAGE_H: f32 = 30.0;
/// The share of a row the command's name takes, so the descriptions start in one column.
const NAME_COLUMN: f32 = 0.34;
/// How far from the composer's box, from the window's edges and from the title bar it stays.
const GAP: f32 = 6.0;
const MARGIN: f32 = 8.0;
const TOP_RESERVE: f32 = 48.0;

/// The height the rows of `view` need.
fn natural_height(view: &MenuView) -> f32 {
    let headings = usize::from(!view.header.is_empty()) + view.sections.iter().filter(|s| !s.label.is_empty()).count();
    let rows: usize = view.sections.iter().map(|s| s.items.len()).sum();
    let message = if view.message.is_empty() { 0.0 } else { MESSAGE_H };
    2.0 * PANEL_PAD + headings as f32 * PANEL_LABEL_H + rows as f32 * PANEL_ROW_H + message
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
    let left = (caret.left() - px(PANEL_PAD + PANEL_INSET)).min(viewport.width - width - margin).max(margin);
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
        let (bounds, _) = place(caret, self.panels.composer.get(), window.viewport_size(), natural_height(view));
        // A list cut at its height keeps its rows clear of the scrollbar.
        let cut = px(natural_height(view)) > bounds.size.height;
        let list = self.command_list(view, open, cut, cx);
        let content = div()
            .relative()
            .size_full()
            .child(list)
            // A list cut at its height says so.
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.menu.scroll)));
        let composer = self.panels.composer.clone();
        let panel = grown("composer-command-menu", caret, bounds, u, content, cx).when(open, |el| {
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
        });
        Some(over_window(panel, window))
    }

    fn command_row(&self, view: &MenuView, at: usize, item: &MenuItem, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx).clone();
        let ink = if item.disabled { t.fg_muted } else { t.fg };
        let note = |text: &str| div().truncate().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(text.to_owned()));
        let title = SharedString::from(item.title.clone());
        let face = h_flex().w_full().items_center().gap(px(PANEL_GAP)).text_color(ink);
        let face = match icon_of(view.kind, item) {
            // A file: its mark, its name and, right after it, where it is.
            Some(icon) => face
                .child(lucide(icon, ICON_SM, cx).flex_shrink_0())
                .child(div().max_w(relative(0.6)).flex_shrink_0().truncate().child(title))
                .when(!item.detail.is_empty(), |el| el.child(note(&item.detail).flex_1().min_w_0())),
            // A command: two columns. A row with no description says why in its place.
            None => {
                let (about, why) = if item.detail.is_empty() { (&item.reason, "") } else { (&item.detail, item.reason.as_str()) };
                face.child(div().w(relative(NAME_COLUMN)).flex_shrink_0().truncate().child(title))
                    .child(note(about).flex_1().min_w_0())
                    .when(!why.is_empty(), |el| el.child(note(why).flex_shrink_0().max_w(relative(0.45))))
            }
        };
        let spoken: SharedString = match (item.detail.is_empty(), item.reason.is_empty()) {
            (_, false) => format!("{}, unavailable: {}", item.title, item.reason).into(),
            (false, true) => format!("{}, {}", item.title, item.detail).into(),
            (true, true) => item.title.clone().into(),
        };
        let cursor = self.menu.state.cursor() == Some(at);
        let mut button = panel_row(("composer-command-row", at), spoken, PANEL_ROW_H, cursor, !item.disabled, face, cx);
        // The vendor's whole line, which the row may cut.
        if open && view.kind == MenuKind::Slash && !item.detail.is_empty() {
            button = button.tooltip(SharedString::from(item.detail.clone()));
        }
        if open && !item.disabled {
            button = button.on_click(cx.listener(move |this, _, window, cx| this.pick_command(at, window, cx)));
        }
        div()
            .id(("composer-command-hold", at))
            .w_full()
            .flex_shrink_0()
            .child(button)
            .when(open, |el| {
                el.on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.menu.state.hover(at) {
                        cx.notify();
                    }
                }))
            })
            .into_any_element()
    }

    fn command_list(&self, view: &MenuView, open: bool, cut: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx).clone();
        let words = |text: &str, height: f32| {
            let line = div().w_full().min_w_0().truncate().child(SharedString::from(text.to_owned()));
            div().h(px(height)).flex_shrink_0().px(px(PANEL_INSET)).flex().items_center().text_size(px(TEXT_SM)).child(line)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        if !view.header.is_empty() {
            children.push(words(&view.header, PANEL_LABEL_H).text_color(t.fg_muted).into_any_element());
        }
        let mut at = 0;
        for section in &view.sections {
            if !section.label.is_empty() {
                children.push(words(&section.label, PANEL_LABEL_H).text_color(t.fg_muted).into_any_element());
            }
            for item in &section.items {
                children.push(self.command_row(view, at, item, open, cx));
                at += 1;
            }
        }
        if !view.message.is_empty() {
            children.push(words(&view.message, MESSAGE_H).text_color(t.fg_muted).into_any_element());
        }
        v_flex()
            .id("composer-command-list")
            .size_full()
            .p(px(PANEL_PAD))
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
        assert_eq!((above.bottom(), above.left()), (screen_px(644.0), screen_px(284.0)));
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
