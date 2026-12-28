//! The permission-mode menu and the workspace menu (FUG-578, FUG-607): the host's rows with the one in use checked. A
//! pick closes. A mode has a line about it only where what it does is known from the code or the host.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::ComposerTarget;
use ui_kit::{lucide, panel_row, px, Level, Tokens, ICON_MD, ICON_SM, PANEL_GAP, PANEL_PAD, PANEL_ROW2_H, PANEL_ROW_H, TEXT_SM};

use crate::composer::Composer;
use crate::composer_panels::Kind;

pub(crate) struct MenuRow {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) checked: bool,
    pub(crate) auto_approves: bool,
}

/// The mark of a mode and what it does. The words come only from what the code and the host say: the vendor's default is
/// its own, the vendors' `plan` is their read-only planning mode, Codex's two presets are a sandbox level with approval
/// on request, and `auto_approves` is the host's flag. Any other mode has the host's name alone.
fn mode_words(id: &str, auto_approves: bool) -> (Lucide, Option<&'static str>) {
    if auto_approves {
        return (Lucide::ShieldAlert, Some("Approves actions by itself."));
    }
    match id {
        "" | "default" => (Lucide::ShieldCheck, Some("The vendor's own default.")),
        "plan" => (Lucide::Map, Some("Read-only planning.")),
        "on-request/read-only" => (Lucide::Eye, Some("Read-only sandbox. Asks for the rest.")),
        "on-request/workspace-write" => (Lucide::Pencil, Some("Reads and edits the workspace. Asks for the rest.")),
        "acceptEdits" | "accept-edits" => (Lucide::Pencil, None),
        _ => (Lucide::Shield, None),
    }
}

impl Composer {
    pub(crate) fn menu_rows(&self, kind: Kind, cx: &gpui::App) -> Vec<MenuRow> {
        let st = self.store.read(cx).state();
        let row = |id: &str, label: &str, checked: bool, auto_approves: bool| MenuRow {
            id: id.to_owned(),
            label: label.to_owned(),
            checked,
            auto_approves,
        };
        match (kind, st.target()) {
            (Kind::Mode, ComposerTarget::Draft(_)) => st
                .draft()
                .map(|d| d.modes.iter().map(|m| row(&m.id, &m.label, m.id == d.choice.permission_mode, m.auto_approves)).collect())
                .unwrap_or_default(),
            (Kind::Mode, ComposerTarget::Session(_)) => match (st.host(), st.info()) {
                (Some(h), Some(i)) => h.modes.iter().map(|m| row(&m.id, &m.label, m.id == i.permission_mode, m.auto_approves)).collect(),
                _ => Vec::new(),
            },
            (Kind::Workspace, _) => {
                st.draft().map(|d| d.usable_roots.iter().map(|r| row(r, r, *r == d.folder_name, false)).collect()).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn pick_menu_row(&mut self, kind: Kind, at: usize, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if !self.panel_open(kind) {
            return;
        }
        let Some(id) = self.menu_rows(kind, cx).into_iter().nth(at).map(|r| r.id) else { return };
        let draft = matches!(self.store.read(cx).state().target(), ComposerTarget::Draft(_));
        self.store.update(cx, |s, cx| match kind {
            Kind::Workspace => s.pick_root(&id, cx),
            Kind::Mode if draft => s.pick_draft_mode(&id, cx),
            Kind::Mode => s.set_mode(&id, cx),
            Kind::Agent | Kind::Library | Kind::Context | Kind::Limits | Kind::Mcp | Kind::Add => {}
        });
        self.close_panels(window, cx);
    }

    fn menu_row(&self, kind: Kind, at: usize, row: MenuRow, cx: &mut Context<Self>) -> (f32, AnyElement) {
        let t = Tokens::of(cx).clone();
        let (icon, why) = match kind {
            Kind::Mode => mode_words(&row.id, row.auto_approves),
            _ => (Lucide::Folder, None),
        };
        let tint = if row.auto_approves { t.level(Level::Warning) } else { t.icon_muted };
        let height = if why.is_some() { PANEL_ROW2_H } else { PANEL_ROW_H };
        let words = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(row.label.clone()))
            .when_some(why, |el, why| el.child(div().truncate().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(why)));
        let mark =
            div().w(px(ICON_SM)).flex_shrink_0().when(row.checked, |el| el.child(lucide(Lucide::Check, ICON_SM, cx).text_color(t.fg)));
        let face = h_flex()
            .w_full()
            .items_center()
            .gap(px(PANEL_GAP))
            .child(lucide(icon, ICON_MD, cx).text_color(tint).flex_shrink_0())
            .child(words)
            .child(mark);
        let mut spoken = row.label.clone();
        for part in why.into_iter().chain(row.checked.then_some("selected")) {
            spoken.push_str(", ");
            spoken.push_str(part);
        }
        let button = panel_row((kind.id(), at), spoken, height, self.panels.cursor == Some(at), true, face, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.pick_menu_row(kind, at, window, cx)));
        (height, button.into_any_element())
    }

    /// The menu's natural height and its content.
    pub(crate) fn menu_panel(&mut self, kind: Kind, cx: &mut Context<Self>) -> (f32, Div) {
        let rows = self.menu_rows(kind, cx);
        let mut height = 2.0 * PANEL_PAD;
        let items: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(at, row)| {
                let (row_h, row) = self.menu_row(kind, at, row, cx);
                height += row_h;
                row
            })
            .collect();
        let pop = self.panels.pop(kind);
        let content = v_flex()
            .id(kind.id())
            .track_focus(&pop.focus)
            .size_full()
            .p(px(PANEL_PAD))
            .overflow_y_scroll()
            .track_scroll(&pop.scroll)
            .children(items);
        (height, div().flex().flex_col().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mode_whose_meaning_is_known_is_explained() {
        for id in ["", "default", "plan", "on-request/read-only", "on-request/workspace-write"] {
            assert!(mode_words(id, false).1.is_some(), "{id:?}");
        }
        for id in ["acceptEdits", "accept-edits", "dontAsk", "someNewMode"] {
            assert!(mode_words(id, false).1.is_none(), "{id:?}");
        }
        assert_eq!(mode_words("someNewMode", true).1, Some("Approves actions by itself."));
    }
}
