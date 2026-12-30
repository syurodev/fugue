//! A dropdown menu that is built again when what it lists changes while it is open. The Kit builds a menu once for each
//! opening, so a row that removes itself would leave the others acting on what is no longer there (FUG-496).

use gpui::prelude::*;
use gpui::{App, DismissEvent, ElementId, Entity, Focusable as _, SharedString, Subscription, Window};
use gpui_component::button::Button;
use gpui_component::menu::PopupMenu;
use gpui_component::popover::Popover;

use crate::tab_bar::MenuBuilder;

/// The menu of one opening, and what it was built for.
struct Held {
    listed: SharedString,
    menu: Entity<PopupMenu>,
    _closed: Subscription,
}

/// `trigger` opening the menu of `build`. `listed` names the rows: another value builds the menu again.
pub(crate) fn live_menu(id: impl Into<ElementId>, trigger: Button, listed: SharedString, build: MenuBuilder) -> impl IntoElement {
    let id: ElementId = id.into();
    let state = ElementId::from((id.clone(), "menu"));
    Popover::new(id).appearance(false).overlay_closable(false).trigger(trigger).content(move |_, window, cx| {
        let held = window.use_keyed_state(state.clone(), cx, |_, _| None::<Held>);
        if let Some(held) = held.read(cx).as_ref().filter(|held| held.listed == listed) {
            return held.menu.clone();
        }
        let menu = open(build.clone(), window, cx);
        let popover = cx.entity().downgrade();
        let forget = held.downgrade();
        let closed = window.subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx: &mut App| {
            popover.update(cx, |popover, cx| popover.dismiss(window, cx)).ok();
            forget.update(cx, |held, _| *held = None).ok();
        });
        let kept = Held { listed: listed.clone(), menu: menu.clone(), _closed: closed };
        held.update(cx, |held, _| *held = Some(kept));
        menu
    })
}

fn open(build: MenuBuilder, window: &mut Window, cx: &mut App) -> Entity<PopupMenu> {
    let menu = PopupMenu::build(window, cx, move |menu, window, cx| build(menu, window, cx));
    menu.focus_handle(cx).focus(window, cx);
    menu
}

#[cfg(test)]
#[path = "live_menu_tests.rs"]
mod tests;
