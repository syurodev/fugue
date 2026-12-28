//! The sidebar's view menu (FUG-693): the order of every workspace's sessions and the activity filter. The button
//! says what differs from the defaults in its tooltip and label, and wears a dot.

use fugue_store::{Recency, SessionOrder, SessionStore, SidebarView};
use gpui::prelude::*;
use gpui::{div, App, Context, Entity, IntoElement};
use gpui_component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{icon_button, no_click, ButtonKind, ControlSize, Tokens, CONTROL_H_COMPACT, ICON_MD};

use crate::frame::AppFrame;
use ui_kit::px;

/// The side of the dot, in design pixels.
const DOT: f32 = 6.0;
/// Puts the dot's middle on the corner of the icon inside the button.
const DOT_INSET: f32 = (CONTROL_H_COMPACT - ICON_MD - DOT) / 2.0;

/// What the button is called: what differs from the defaults, else what it opens.
pub(crate) fn label_of(view: SidebarView) -> String {
    view.summary().unwrap_or_else(|| "Sort and filter sessions".to_owned())
}

/// A submenu's line, with the choice in force.
fn line(name: &str, chosen: &str) -> String {
    format!("{name}: {chosen}")
}

/// One choice of a submenu: `view` with it taken.
fn choice(menu: PopupMenu, label: &'static str, store: &Entity<SessionStore>, checked: bool, view: SidebarView) -> PopupMenu {
    let store = store.clone();
    menu.item(
        PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| store.update(cx, |store, cx| store.set_sidebar_view(view, cx))),
    )
}

impl AppFrame {
    pub(crate) fn view_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.store.read(cx).tree().view();
        let store = self.store.clone();
        let button = icon_button("sidebar-view", ButtonKind::Ghost, Lucide::ListFilter, label_of(view), ControlSize::Compact, cx, no_click)
            .dropdown_menu(move |menu, window, cx| view_items(menu, &store, window, cx));
        let dot = Tokens::of(cx).fg;
        div().relative().child(button).when(!view.is_default(), |el| {
            el.child(div().absolute().top(px(DOT_INSET)).right(px(DOT_INSET)).size(px(DOT)).rounded_full().bg(dot))
        })
    }
}

fn view_items(menu: PopupMenu, store: &Entity<SessionStore>, window: &mut gpui::Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let chosen = |cx: &App| store.read(cx).tree().view();
    let view = chosen(cx);
    let by = store.clone();
    let menu = menu.submenu(line("Sort by", view.order.label()), window, cx, move |menu, _, cx| {
        let view = by.read(cx).tree().view();
        SessionOrder::ALL
            .into_iter()
            .fold(menu, |menu, order| choice(menu, order.label(), &by, view.order == order, SidebarView { order, ..view }))
    });
    let within = store.clone();
    let menu = menu.submenu(line("Last activity", view.recency.label()), window, cx, move |menu, _, cx| {
        let view = within.read(cx).tree().view();
        Recency::ALL
            .into_iter()
            .fold(menu, |menu, recency| choice(menu, recency.label(), &within, view.recency == recency, SidebarView { recency, ..view }))
    });
    let reset = store.clone();
    menu.separator().item(
        PopupMenuItem::new("Reset to defaults")
            .disabled(view.is_default())
            .on_click(move |_, _, cx| reset.update(cx, |store, cx| store.set_sidebar_view(SidebarView::default(), cx))),
    )
}

#[cfg(test)]
#[path = "sidebar_menu_tests.rs"]
mod tests;
