//! The permission-mode menu and the workspace menu (FUG-578): the host's rows with the one in use checked. A pick closes.

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::v_flex;

use fugue_store::ComposerTarget;
use ui_kit::{option_row, px, ROW_H};

use crate::composer::Composer;
use crate::composer_panels::Kind;

/// The inset of a panel's content, and its border.
pub(crate) const PANEL_PAD: f32 = 8.0;

pub(crate) struct MenuRow {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) checked: bool,
}

impl Composer {
    pub(crate) fn menu_rows(&self, kind: Kind, cx: &gpui::App) -> Vec<MenuRow> {
        let st = self.store.read(cx).state();
        let row = |id: &str, label: &str, checked: bool| MenuRow { id: id.to_owned(), label: label.to_owned(), checked };
        match (kind, st.target()) {
            (Kind::Mode, ComposerTarget::Draft(_)) => st
                .draft()
                .map(|d| d.modes.iter().map(|m| row(&m.id, &m.label, m.id == d.choice.permission_mode)).collect())
                .unwrap_or_default(),
            (Kind::Mode, ComposerTarget::Session(_)) => match (st.host(), st.info()) {
                (Some(h), Some(i)) => h.modes.iter().map(|m| row(&m.id, &m.label, m.id == i.permission_mode)).collect(),
                _ => Vec::new(),
            },
            (Kind::Workspace, _) => {
                st.draft().map(|d| d.usable_roots.iter().map(|r| row(r, r, *r == d.folder_name)).collect()).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn pick_menu_row(&mut self, kind: Kind, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(kind) {
            return;
        }
        let Some(id) = self.menu_rows(kind, cx).into_iter().nth(at).map(|r| r.id) else { return };
        let draft = matches!(self.store.read(cx).state().target(), ComposerTarget::Draft(_));
        self.store.update(cx, |s, cx| match kind {
            Kind::Workspace => s.pick_root(&id, cx),
            Kind::Mode if draft => s.pick_draft_mode(&id, cx),
            Kind::Mode => s.set_mode(&id, cx),
            Kind::Agent | Kind::Library | Kind::Context | Kind::Mcp | Kind::Add => {}
        });
        self.close_panels(window, cx);
    }

    /// The menu's natural height and its content.
    pub(crate) fn menu_panel(&mut self, kind: Kind, cx: &mut Context<Self>) -> (f32, Div) {
        let rows = self.menu_rows(kind, cx);
        let height = 2.0 * PANEL_PAD + rows.len().max(1) as f32 * ROW_H + 2.0;
        let pop = self.panels.pop(kind);
        let (focus, scroll) = (pop.focus.clone(), pop.scroll.clone());
        let cursor = self.panels.cursor;
        let items: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(at, r)| {
                option_row((kind.id(), at), r.label, "", r.checked, cursor == Some(at), true, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_menu_row(kind, at, window, cx)))
            })
            .collect();
        let content = v_flex()
            .id(kind.id())
            .track_focus(&focus)
            .size_full()
            .p(px(PANEL_PAD))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .children(items);
        (height, div().flex().flex_col().child(content))
    }
}
