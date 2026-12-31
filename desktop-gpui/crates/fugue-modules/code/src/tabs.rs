//! The tabs in the slot's title bar.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, App, Entity, SharedString, Window};
use gpui_component::h_flex;
use gpui_component::menu::PopupMenuItem;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    closable_tabs, copy_text, fade_in, fade_time, icon_button, px, ButtonKind, ClosableTab, ControlSize, MenuBuilder, MenuItem, TabEvent,
    Tokens, TEXT_CAPTION, TEXT_SM,
};

use crate::slot::{CodeAction, CodeSlot};
use crate::words;

/// The most characters of a path in the list of every tab.
const ROW_CHARS: usize = 44;

/// What a tab's menu does.
const CLOSE: &str = "close";
const CLOSE_OTHERS: &str = "close-others";
const COPY_PATH: &str = "copy-path";

/// One row of the list of every tab.
#[derive(Clone)]
struct Row {
    key: SharedString,
    name: SharedString,
    path: SharedString,
    active: bool,
}

impl CodeSlot {
    /// The strip of the workspace's tabs, for the slot's title bar; `None` with no tab, when the slot's own title
    /// stands. Every tab keeps its icon, narrow or not: it is where the close button goes, so that it never moves.
    pub fn header(slot: &Entity<Self>, cx: &App) -> Option<gpui::AnyElement> {
        let this = slot.read(cx);
        let home = std::env::var("HOME").unwrap_or_default();
        let workspace = this.code.shown().unwrap_or_default().to_owned();
        let mut details = Vec::new();
        let tabs: Vec<ClosableTab> = this
            .code
            .tabs()
            .map(|tab| {
                let at = (workspace.clone(), tab.root.clone(), tab.path.clone());
                let detail = SharedString::from(words::detail(tab, this.resolved.get(&at).map(String::as_str), &home));
                details.push(detail.clone());
                let name = words::plain(words::name(&tab.path));
                ClosableTab::new(words::tab_key(tab), name).detail(detail).icon(words::icon(&tab.path))
            })
            .collect();
        // The strip stays, empty, while the last tab folds away.
        if tabs.is_empty() && this.emptied.is_none() {
            return None;
        }
        let active = this.code.active().map(|(_, tab)| SharedString::from(words::tab_key(tab)));
        let rows: Vec<Row> = tabs
            .iter()
            .zip(details)
            .map(|(tab, path)| Row {
                key: tab.key.clone(),
                name: tab.title.clone(),
                path: SharedString::from(words::cut_path(&path, ROW_CHARS)),
                active: active.as_ref() == Some(&tab.key),
            })
            .collect();
        let all = all_tabs(slot, rows);
        let slot = slot.clone();
        let strip = closable_tabs("code-tabs", tabs, active, move |event, window, cx| asked(&slot, event, window, cx));
        let strip = div().min_w_0().flex().child(strip.in_title_bar("All open files", all));
        // The first tab comes in; the slot's title stood here until now.
        Some(fade_in(strip, "code-tabs-in", fade_time(cx), |t| t))
    }

    fn tab_menu(&self, key: SharedString, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.code.tabs().find(|tab| words::tab_key(tab) == key.as_ref()).map(|tab| {
            let at = (self.code.shown().unwrap_or_default().to_owned(), tab.root.clone(), tab.path.clone());
            self.resolved.get(&at).cloned().unwrap_or_else(|| tab.path.clone())
        }) else {
            return;
        };
        let mut others = MenuItem::new(CLOSE_OTHERS, "Close others").icon(Lucide::ListX);
        if self.code.tabs().count() < 2 {
            others = others.disabled("No other file is open");
        }
        let entries = vec![
            MenuItem::new(CLOSE, "Close").icon(Lucide::X).into(),
            others.into(),
            MenuItem::new(COPY_PATH, ui_kit::COPY_PATH).icon(Lucide::Copy).into(),
        ];
        let slot = cx.entity();
        let pick = move |id: &SharedString, _: &mut Window, cx: &mut App| match id.as_ref() {
            CLOSE => slot.update(cx, |_, cx| cx.emit(CodeAction::Close(key.clone()))),
            CLOSE_OTHERS => slot.update(cx, |_, cx| cx.emit(CodeAction::CloseOthers(key.clone()))),
            _ => copy_text(path.clone(), cx),
        };
        self.menu.clone().update(cx, |menu, cx| menu.open(at, entries, pick, window, cx));
    }
}

fn asked(slot: &Entity<CodeSlot>, event: &TabEvent, window: &mut Window, cx: &mut App) {
    let action = match event {
        TabEvent::Select(key) | TabEvent::Keep(key) => CodeAction::Activate(key.clone()),
        TabEvent::Close(key) => CodeAction::Close(key.clone()),
        TabEvent::Move { key, to } => CodeAction::Move { key: key.clone(), to: *to },
        TabEvent::Menu { key, at } => return slot.update(cx, |slot, cx| slot.tab_menu(key.clone(), *at, window, cx)),
    };
    slot.update(cx, |_, cx| cx.emit(action));
}

/// The menu of every tab: its name over its path, the one in view marked, each with its close. A row acts on its tab's
/// key, so that one built before the tabs changed cannot act on another tab.
fn all_tabs(slot: &Entity<CodeSlot>, rows: Vec<Row>) -> MenuBuilder {
    let slot = slot.clone();
    Rc::new(move |menu, _, _| {
        rows.iter().fold(menu, |menu, row| {
            let Row { key, name, path, active } = row.clone();
            let (pick, shut) = (slot.clone(), slot.clone());
            let (picked, closed) = (key.clone(), key.clone());
            let item = PopupMenuItem::element(move |_, cx| {
                let t = Tokens::of(cx);
                let (fg, subtle) = (t.fg, t.fg_subtle);
                let (shut, closed) = (shut.clone(), closed.clone());
                let close = icon_button(
                    SharedString::from(format!("code-all-close:{closed}")),
                    ButtonKind::Ghost,
                    Lucide::X,
                    format!("Close {name}"),
                    ControlSize::Compact,
                    cx,
                    move |_, _, cx| {
                        cx.stop_propagation();
                        shut.update(cx, |_, cx| cx.emit(CodeAction::Close(closed.clone())));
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
            let item = item.checked(active);
            menu.item(item.on_click(move |_, _, cx| pick.update(cx, |_, cx| cx.emit(CodeAction::Activate(picked.clone())))))
        })
    })
}
