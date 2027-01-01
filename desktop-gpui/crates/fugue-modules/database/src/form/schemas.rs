//! The Schemas tab: which schemas the tree shows. A saved connection's server is asked for all of them, so that a
//! hidden one can be ticked again; a name or a pattern can be typed for any connection.

use fugue_store::{database_warning_text, DbNodeContent, DbRead, DbSchema, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Window};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, checkbox, px, row_icon_button, shown_file_name, text_input, waiting_rows, Banner, BannerTone, ButtonKind, ControlSize,
    FormField, Tokens, TEXT_SM,
};

use super::inputs::set_text;
use super::Form;
use crate::engines::engine;
use crate::fields::{Edit, Field};
use crate::schema_filter::{held_by_pattern, is_pattern, shown, toggled};
use crate::validate::MAX_FILTER_ENTRIES;

impl Form {
    /// Adds the typed name or pattern to the filter.
    pub(super) fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.inputs.pattern.read(cx).value().trim().to_owned();
        if entry.is_empty() {
            return;
        }
        let mut filter = self.draft.schema_filter.clone();
        if !filter.contains(&entry) {
            filter.push(entry);
        }
        set_text(&self.inputs.pattern.clone(), "", window, cx);
        self.edit(Edit::Schemas(filter), cx);
    }

    /// The server's schemas and where their read stands.
    fn schema_read(&self, cx: &gpui::App) -> (Vec<DbSchema>, Vec<&'static str>, DbStatus) {
        let state = self.store.read(cx).state();
        let read = state.all_schemas(&self.workspace.0, &self.draft.id, &self.schema_database());
        let status = read.map_or(DbStatus::NotRead, |read| read.status().clone());
        match read.and_then(DbRead::value) {
            Some(DbNodeContent::Schemas { schemas, warnings, .. }) => {
                let warnings = warnings.iter().map(|warning| database_warning_text(warning.code)).collect();
                (schemas.clone(), warnings, status)
            }
            _ => (Vec::new(), Vec::new(), status),
        }
    }

    pub(super) fn schemas(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let muted = Tokens::of(cx).fg_muted;
        let note = |text: &'static str| div().text_size(px(TEXT_SM)).text_color(muted).child(text);
        let column = v_flex().w_full().gap_3().child(note(engine(self.draft.engine).schemas_hint));
        let (schemas, warnings, status) = self.schema_read(cx);
        let column = match &status {
            _ if !self.draft.saved() => column.child(note("Save the connection to list the server's schemas here.")),
            DbStatus::Loading | DbStatus::NotRead if schemas.is_empty() => {
                column.child(waiting_rows("database-schemas-wait", "Reading the schemas\u{2026}", cx))
            }
            DbStatus::Failed(failure) => {
                let retry = button("database-schemas-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                    .on_click(cx.listener(|this, _, _, cx| this.retry_reads(cx)));
                column.child(Banner::new(BannerTone::Danger, failure.message).trailing(retry))
            }
            _ if schemas.is_empty() => column.child(note("The server lists no schema.")),
            _ => column.child(self.schema_boxes(&schemas, cx)),
        };
        column.children(warnings.into_iter().map(note)).child(self.entries(&schemas, cx)).into_any_element()
    }

    fn schema_boxes(&self, schemas: &[DbSchema], cx: &mut Context<Self>) -> AnyElement {
        let all: Vec<String> = schemas.iter().map(|schema| schema.name.name.clone()).collect();
        let database = self.schema_database();
        let boxes = schemas.iter().enumerate().map(|(ix, schema)| {
            let name = schema.name.name.clone();
            let filter = &self.draft.schema_filter;
            let pattern = held_by_pattern(filter, &name, &database).map(shown_file_name);
            let on = shown(filter, &name, &database);
            let (form, all, database) = (cx.entity().downgrade(), all.clone(), database.clone());
            let change = move |on: bool, _: &mut Window, cx: &mut gpui::App| {
                form.update(cx, |form, cx| {
                    let filter = toggled(&form.draft.schema_filter, &all, &database, &name, on);
                    form.edit(Edit::Schemas(filter), cx);
                })
                .ok();
            };
            let label = match &pattern {
                Some(pattern) => format!("{} (shown by {pattern})", schema.name.display),
                None => schema.name.display.clone(),
            };
            let id = SharedString::from(format!("database-schema-{ix}"));
            checkbox(id, label, on, ControlSize::Compact, change).disabled(pattern.is_some())
        });
        v_flex().w_full().gap_2().children(boxes).into_any_element()
    }

    /// The patterns, and the names the server did not list, each with a way to remove it, and the field that adds.
    fn entries(&self, schemas: &[DbSchema], cx: &mut Context<Self>) -> AnyElement {
        let fg = Tokens::of(cx).fg;
        let listed = |entry: &str| schemas.iter().any(|schema| schema.name.name == entry);
        let own = self.draft.schema_filter.iter().enumerate().filter(|(_, entry)| is_pattern(entry) || !listed(entry));
        let rows: Vec<AnyElement> = own
            .map(|(at, entry)| {
                let words = shown_file_name(entry);
                let remove = cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                    let mut filter = this.draft.schema_filter.clone();
                    if at < filter.len() {
                        filter.remove(at);
                    }
                    this.edit(Edit::Schemas(filter), cx);
                });
                let id = SharedString::from(format!("database-schema-remove-{at}"));
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_SM)).text_color(fg).child(words.clone()))
                    .child(row_icon_button(id, Lucide::X, format!("Remove {words}"), cx, remove))
                    .into_any_element()
            })
            .collect();
        let full = self.draft.schema_filter.len() >= MAX_FILTER_ENTRIES;
        let add = button("database-schema-add", "Add", ButtonKind::Secondary, ControlSize::Default)
            .disabled(full || self.inputs.pattern.read(cx).value().trim().is_empty())
            .on_click(cx.listener(|this, _, window, cx| this.add_entry(window, cx)));
        let input = text_input(&self.inputs.pattern, ControlSize::Default).aria_label("Name or Pattern");
        let control = h_flex().w_full().gap_2().items_center().child(div().flex_1().min_w_0().child(input)).child(add);
        let field =
            FormField::new("Name or Pattern", control).help("* stands for any run of characters.").error(self.error(Field::Schemas, cx));
        v_flex().w_full().gap_2().children(rows).child(field).into_any_element()
    }
}
