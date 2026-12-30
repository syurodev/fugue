//! The tabs in the slot's title bar.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, App, Entity, SharedString};
use gpui_component::h_flex;
use gpui_component::menu::PopupMenuItem;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{closable_tabs, icon_button, px, ButtonKind, ClosableTab, ControlSize, MenuBuilder, TabEvent, Tokens, TEXT_CAPTION, TEXT_SM};

use crate::slot::{CodeAction, CodeSlot};
use crate::words;

impl CodeSlot {
    /// The strip of the workspace's tabs, for the slot's title bar; `None` with no tab, when the slot's own title
    /// stands. Every tab keeps its icon, narrow or not: it is where the close button goes, so that it never moves.
    pub fn header(slot: &Entity<Self>, cx: &App) -> Option<gpui::AnyElement> {
        let this = slot.read(cx);
        let tabs: Vec<ClosableTab> = this
            .code
            .tabs()
            .map(|tab| {
                ClosableTab::new(words::key(tab), words::name(&tab.path).to_owned()).detail(tab.path.clone()).icon(words::icon(&tab.path))
            })
            .collect();
        if tabs.is_empty() {
            return None;
        }
        let keys: Vec<SharedString> = tabs.iter().map(|tab| tab.key.clone()).collect();
        let at = this.code.active().map(|(at, _)| at);
        let home = std::env::var("HOME").unwrap_or_default();
        let rows = tabs.iter().map(|tab| {
            let path = tab.detail.as_deref().map(|path| words::at_home(path, &home)).unwrap_or_default();
            (tab.title.clone(), SharedString::from(path))
        });
        let all = all_tabs(slot, rows.collect(), at);
        let active = at.and_then(|at| keys.get(at).cloned());
        let slot = slot.clone();
        let strip = closable_tabs("code-tabs", tabs, active, move |event, _, cx| {
            let at = |key: &SharedString| keys.iter().position(|held| held == key);
            let action = match event {
                TabEvent::Select(key) | TabEvent::Keep(key) => at(key).map(CodeAction::Activate),
                TabEvent::Close(key) => at(key).map(CodeAction::Close),
                TabEvent::Move { key, to } => at(key).map(|from| CodeAction::Move { from, to: *to }),
                TabEvent::Menu { .. } => None,
            };
            if let Some(action) = action {
                slot.update(cx, |_, cx| cx.emit(action));
            }
        });
        Some(div().min_w_0().flex().child(strip.in_title_bar("All open files", all)).into_any_element())
    }
}

/// The menu of every tab: its name over its path, the one in view marked, each with its close.
fn all_tabs(slot: &Entity<CodeSlot>, tabs: Vec<(SharedString, SharedString)>, active: Option<usize>) -> MenuBuilder {
    let slot = slot.clone();
    Rc::new(move |menu, _, _| {
        tabs.iter().enumerate().fold(menu, |menu, (at, (name, path))| {
            let (name, path) = (name.clone(), path.clone());
            let (pick, shut) = (slot.clone(), slot.clone());
            let row = PopupMenuItem::element(move |_, cx| {
                let t = Tokens::of(cx);
                let (fg, subtle) = (t.fg, t.fg_subtle);
                let shut = shut.clone();
                let close = icon_button(
                    ("code-all-close", at),
                    ButtonKind::Ghost,
                    Lucide::X,
                    format!("Close {name}"),
                    ControlSize::Compact,
                    cx,
                    move |_, _, cx| {
                        cx.stop_propagation();
                        shut.update(cx, |_, cx| cx.emit(CodeAction::Close(at)));
                    },
                );
                h_flex()
                    .w(px(280.0))
                    .py(px(2.0))
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(TEXT_SM)).text_color(fg).child(name.clone()))
                            // A file at the top of its root has no path beyond its name.
                            .children(
                                (path != name).then(|| div().truncate().text_size(px(TEXT_CAPTION)).text_color(subtle).child(path.clone())),
                            ),
                    )
                    .child(close)
            });
            let row = row.checked(active == Some(at));
            menu.item(row.on_click(move |_, _, cx| pick.update(cx, |_, cx| cx.emit(CodeAction::Activate(at)))))
        })
    })
}
