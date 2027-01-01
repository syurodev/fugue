//! The Schemas tab: which schemas the tree shows. A saved connection's server is asked for all of them, so that a
//! hidden one can be ticked again; a name or a pattern can be typed for any connection.

use fugue_store::DbStatus;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, field_error, px, row_icon_button, shown_file_name, text_input, waiting_rows, Banner, BannerTone, ButtonKind, ControlSize,
    FormField, Tokens, TEXT_SM,
};

use super::inputs::set_text;
use super::Form;
use crate::engines::engine;
use crate::fields::{Edit, Field};
use crate::schema_filter::{added, Refused};
use crate::validate::MAX_FILTER_ENTRIES;

impl Form {
    /// Adds the typed name or pattern to the filter.
    pub(super) fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.inputs.pattern.read(cx).value().trim().to_owned();
        if entry.is_empty() || self.draft.saving {
            return;
        }
        match added(&self.draft.schema_filter, &entry) {
            Ok(filter) => {
                set_text(&self.inputs.pattern.clone(), "", window, cx);
                self.edit(Edit::Schemas(filter), window, cx);
            }
            // The text stays, to be added once there is room.
            Err(refused) => {
                self.refused = Some(refused);
                cx.notify();
            }
        }
    }

    pub(super) fn schemas(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).fg_muted;
        let note = |text: &'static str| div().text_size(px(TEXT_SM)).text_color(muted).child(text);
        let row = engine(self.draft.engine);
        let mut column = v_flex().w_full().gap_3().child(note(row.schemas_hint));
        if self.draft.saved() && row.schemas_of_database && self.draft.database.trim() != self.base.database.trim() {
            column = column.child(note("These are the schemas of the saved database. Save to list those of the one typed now."));
        }
        let list = &self.schema_list;
        let listed = self.draft.saved() && !list.names.is_empty();
        let column = match &list.status {
            _ if !self.draft.saved() => column.child(note("Save the connection to list the server's schemas here.")),
            DbStatus::Loading | DbStatus::NotRead if !listed => {
                column.child(waiting_rows("database-schemas-wait", "Reading the schemas\u{2026}", cx))
            }
            // The banner above says why nothing can be read: a retry would find nothing.
            DbStatus::Failed(_) if self.gone => column,
            DbStatus::Failed(failure) => {
                let retry = button("database-schemas-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_reads(cx)));
                column.child(Banner::new(BannerTone::Danger, failure.message).trailing(retry))
            }
            _ if !listed => column.child(note("The server lists no schema.")),
            _ => {
                // The error of the filter stands over the list it is about.
                let error = self.error(Field::Schemas).map(|text| field_error(text, cx));
                let rows = div().w_full().h(px(list.height())).child(list.list.clone());
                // Under the list: the row that was pressed stays under the pointer.
                let last = self.refused.filter(|refused| *refused == Refused::LastShown);
                column.children(error).child(rows).children(last.map(|refused| field_error(refused.words(), cx)))
            }
        };
        let warnings = self.schema_list.warnings.clone().into_iter().map(note);
        column.children(warnings).child(self.entries(listed, cx)).into_any_element()
    }

    /// The patterns, and the names the server did not list, each with a way to remove it, and the field that adds.
    fn entries(&mut self, listed: bool, cx: &mut Context<Self>) -> AnyElement {
        let fg = Tokens::of(cx).fg;
        let busy = self.draft.saving;
        let filter = &self.draft.schema_filter;
        // With no server list, every entry is one of its own.
        let own: Vec<usize> = if listed { self.schema_list.own.clone() } else { (0..filter.len()).collect() };
        let rows: Vec<AnyElement> = own
            .into_iter()
            .take(MAX_FILTER_ENTRIES)
            .filter_map(|at| Some((at, shown_file_name(filter.get(at)?))))
            .map(|(at, words)| {
                let remove = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>| {
                    let mut filter = this.draft.schema_filter.clone();
                    if at < filter.len() {
                        filter.remove(at);
                    }
                    this.edit(Edit::Schemas(filter), window, cx);
                });
                let id = SharedString::from(format!("database-schema-remove-{at}"));
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_SM)).text_color(fg).child(words.clone()))
                    .child(row_icon_button(id, Lucide::X, format!("Remove {words}"), cx, remove).disabled(busy))
                    .into_any_element()
            })
            .collect();
        let show_all = (!filter.is_empty()).then(|| {
            let clear = cx.listener(|this, _, window, cx| this.edit(Edit::Schemas(Vec::new()), window, cx));
            let all = button("database-schema-all", "Show All Schemas", ButtonKind::Secondary, ControlSize::Compact);
            h_flex().w_full().child(all.disabled(busy).on_click(clear))
        });
        let full = self.draft.schema_filter.len() >= MAX_FILTER_ENTRIES;
        let add = button("database-schema-add", "Add", ButtonKind::Secondary, ControlSize::Default)
            .disabled(busy || full || self.inputs.pattern.read(cx).value().trim().is_empty())
            .on_click(cx.listener(|this, _, window, cx| this.add_entry(window, cx)));
        let input = text_input(&self.inputs.pattern, ControlSize::Default).aria_label("Name or Pattern").disabled(busy);
        let control = h_flex().w_full().gap_2().items_center().child(div().flex_1().min_w_0().child(input)).child(add);
        let full = self.refused.filter(|refused| *refused == Refused::Full).map(Refused::words);
        let error = full.or_else(|| self.error(Field::Schemas).filter(|_| !listed));
        let field = FormField::new("Name or Pattern", control).help("* stands for any run of characters.").error(error);
        let field = self.at(Field::Schemas, field);
        v_flex().w_full().gap_2().children(show_all).children(rows).child(field).into_any_element()
    }
}
