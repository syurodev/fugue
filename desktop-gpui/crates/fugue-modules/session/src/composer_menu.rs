//! The composer's chips and the menus they open (FUG-413): the mode, model and effort chips, each a ghost Kit button
//! that opens a popover above it. The rows are the host's: a group's title and reason, a row's label and its check;
//! a group the host dimmed with a reason is drawn dim and cannot be picked.

use std::rc::Rc;

use fugue_kit::{button, lucide, ButtonKind, ControlSize, Tokens, ICON_SM, RADIUS_ROW, ROW_H, TEXT_BODY, TEXT_CAPTION};
use gpui::prelude::*;
use gpui::{div, px, Anchor, App, ElementId, FontWeight, IntoElement, Window};
use gpui_component::popover::{Popover, PopoverState};
use gpui_component::Disableable as _;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

/// How tall a menu grows before it scrolls.
const MENU_MAX_H: f32 = 340.0;
const MENU_MIN_W: f32 = 220.0;

/// What picking a row does.
pub type Pick = Rc<dyn Fn(&mut App)>;

/// One thing a menu shows.
#[derive(Clone)]
pub enum MenuEntry {
    /// A group's title, with the host's reason under it when the group is dimmed.
    Header {
        title: String,
        reason: String,
    },
    Row {
        label: String,
        sub: String,
        checked: bool,
        on_pick: Option<Pick>,
    },
}

/// A ghost button with its label and a chevron: the trigger of a menu.
fn chip_button(id: impl Into<ElementId>, label: &str, cx: &App) -> gpui_component::button::Button {
    button(id, label.to_owned(), ButtonKind::Ghost, ControlSize::Compact).child(lucide(Lucide::ChevronDown, ICON_SM, cx))
}

fn entry(index: usize, entry: &MenuEntry, popover: &gpui::Entity<PopoverState>, t: &Tokens, check: gpui::AnyElement) -> gpui::AnyElement {
    match entry {
        MenuEntry::Header { title, reason } => v_flex()
            .px_2()
            .pt_2()
            .pb_1()
            .child(div().text_size(px(TEXT_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(t.fg_muted).child(title.clone()))
            .when(!reason.is_empty(), |el| el.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_subtle).child(reason.clone())))
            .into_any_element(),
        MenuEntry::Row { label, sub, checked, on_pick } => {
            let enabled = on_pick.is_some();
            let wash = t.fill_soft;
            let row = h_flex()
                .id(("menu-row", index))
                .h(px(ROW_H))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(px(RADIUS_ROW))
                .text_size(px(TEXT_BODY))
                .text_color(if enabled { t.fg } else { t.fg_subtle })
                .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                .when(!sub.is_empty(), |el| el.child(div().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(sub.clone())))
                .child(div().w(px(ICON_SM)).flex_shrink_0().when(*checked, |el| el.child(check)));
            match on_pick {
                Some(pick) => {
                    let (pick, popover) = (pick.clone(), popover.clone());
                    row.cursor_pointer()
                        .hover(move |s| s.bg(wash))
                        .on_click(move |_, window, cx| {
                            pick(cx);
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                        })
                        .into_any_element()
                }
                None => row.into_any_element(),
            }
        }
    }
}

/// A chip that opens `entries` above it. `on_open` runs when it opens (the host's menu is read again).
pub fn menu_chip(
    id: &'static str,
    label: &str,
    enabled: bool,
    entries: Vec<MenuEntry>,
    on_open: impl Fn(&mut App) + 'static,
    cx: &App,
) -> gpui::AnyElement {
    let trigger = chip_button(id, label, cx);
    let entries = Rc::new(entries);
    if !enabled {
        return trigger.disabled(true).into_any_element();
    }
    let t = Tokens::of(cx).clone();
    Popover::new(ElementId::from(id))
        .anchor(Anchor::BottomLeft)
        .trigger(trigger)
        .on_open_change(move |open, _: &mut Window, cx| {
            if *open {
                on_open(cx);
            }
        })
        .content(move |_, _, cx| {
            let popover = cx.entity();
            v_flex().id("menu-list").min_w(px(MENU_MIN_W)).max_h(px(MENU_MAX_H)).overflow_y_scroll().children(
                entries.iter().enumerate().map(|(i, e)| entry(i, e, &popover, &t, lucide(Lucide::Check, ICON_SM, cx).into_any_element())),
            )
        })
        .into_any_element()
}
