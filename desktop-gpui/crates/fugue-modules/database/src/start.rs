//! The start screen: the connections of the workspace, Global ones first, each a row that opens its form.

use fugue_store::{DbConnection, DbEngine, DbScope, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, FontWeight, SharedString};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, color_dot, panel_row, px, scrollbar_for, shown_file_name, waiting_rows, Banner, BannerTone, ButtonKind, ControlSize,
    EmptyState, Tokens, PANEL_ROW_H, TEXT_BODY, TEXT_SM,
};

use crate::chip::env_chip;
use crate::engines::engine;
use crate::slot::DatabaseSlot;

const LOCKED: &str = "The vault is locked, so only names are shown. Unlock it to see the details and to make changes.";
const EMPTY: &str = "A connection holds a server, a user and how to reach it. Use a read-only role for connections an agent may use.";
/// The widest the list is drawn.
const LIST_MAX_W: f32 = 640.0;
const DOT: f32 = 10.0;

fn row(connection: &DbConnection, ix: usize, withheld: bool, cx: &mut Context<DatabaseSlot>) -> AnyElement {
    let name = shown_file_name(&connection.name);
    let kind = (connection.engine != DbEngine::Unknown).then(|| engine(connection.engine).label);
    let label = connection.env_label.clone();
    let spoken = [Some(name.as_str()), kind, (!label.is_empty()).then_some(label.as_str())];
    let spoken = spoken.into_iter().flatten().collect::<Vec<_>>().join(", ");
    let t = Tokens::of(cx);
    let (fg, muted) = (t.fg, t.fg_muted);
    let face = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .items_center()
        .child(div().flex_shrink_0().size(px(DOT)).child(color_dot(&connection.color, DOT)))
        .child(div().flex_1().min_w_0().truncate().text_color(fg).child(name))
        .children(kind.map(|kind| div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(muted).child(kind)))
        .when(!label.is_empty(), |face| face.child(div().flex_shrink_0().child(env_chip(&label, cx))));
    let id = connection.id.clone();
    panel_row(("database-connection", ix), spoken, PANEL_ROW_H, false, !withheld, face, cx)
        .on_click(cx.listener(move |this, _, window, cx| this.open_form(Some(id.clone()), window, cx)))
        .into_any_element()
}

fn heading(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let muted = Tokens::of(cx).fg_muted;
    let words = div().text_size(px(TEXT_SM)).font_weight(FontWeight::MEDIUM).text_color(muted).truncate().child(text.into());
    words.w_full().min_w_0().px_2().pt_2().pb_1().into_any_element()
}

impl DatabaseSlot {
    fn new_button(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        button("database-new", "New Connection", ButtonKind::Primary, ControlSize::Compact)
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx)))
            .into_any_element()
    }

    /// The two groups, each under its heading; an empty group is left out.
    fn groups(&self, connections: &[DbConnection], withheld: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let own = |connection: &&DbConnection| connection.scope == DbScope::Workspace;
        let workspace = match self.workspace.1.is_empty() {
            true => "Workspace".to_owned(),
            false => format!("Workspace \u{b7} {}", shown_file_name(&self.workspace.1)),
        };
        let global: Vec<&DbConnection> = connections.iter().filter(|c| !own(c)).collect();
        let local: Vec<&DbConnection> = connections.iter().filter(own).collect();
        let mut out = Vec::new();
        let mut ix = 0;
        for (title, group) in [("Global".to_owned(), global), (workspace, local)] {
            if group.is_empty() {
                continue;
            }
            out.push(heading(title, cx));
            for connection in group {
                out.push(row(connection, ix, withheld, cx));
                ix += 1;
            }
        }
        out
    }

    pub(crate) fn start(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.read(cx).state();
        let workspace = &self.workspace.0;
        let withheld = state.is_withheld(workspace);
        let status = state.list_status(workspace).clone();
        let connections: Vec<DbConnection> = state.connections(workspace).cloned().collect();
        let empty = connections.is_empty();

        let mut column = v_flex().w_full().max_w(px(LIST_MAX_W)).mx_auto().gap_1().p_3();
        if withheld {
            column = column.child(Banner::new(BannerTone::Warning, LOCKED));
        }
        if let DbStatus::Failed(failure) = &status {
            let retry = button("database-list-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                .on_click(cx.listener(|this, _, _, cx| this.read_list(cx)));
            column = column.child(Banner::new(BannerTone::Danger, failure.message).title("Connections").trailing(retry));
        }
        if empty {
            column = match status {
                DbStatus::Loading | DbStatus::NotRead if !withheld => {
                    column.child(waiting_rows("database-list-wait", "Reading the connections\u{2026}", cx))
                }
                DbStatus::Loaded => {
                    let state = EmptyState::new(Lucide::Database, "No database connections yet").description(EMPTY);
                    column.child(div().w_full().py_6().child(state.action(self.new_button(withheld, cx))))
                }
                _ => column,
            };
        } else {
            let t = Tokens::of(cx);
            let fg = t.fg;
            let title = div().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(fg).child("Connections");
            let top = h_flex()
                .w_full()
                .flex_wrap()
                .gap_2()
                .items_center()
                .justify_between()
                .px_2()
                .child(title)
                .child(self.new_button(withheld, cx));
            column = column.child(top).children(self.groups(&connections, withheld, cx));
        }
        let body = div().id("database-start").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(column);
        div().flex_1().min_h_0().size_full().child(scrollbar_for(body, &self.scroll).h_full()).into_any_element()
    }
}
