//! The server's schemas as rows of a virtual list, each with a tick. What a row shows is worked out once for
//! each change of the names or the filter, and only the rows in view are built.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fugue_store::{DbNodeContent, DbRead, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, Role, SharedString, Subscription, Window};
use gpui_component::h_flex;
use ui_kit::{check_mark, px, ListEvent, ListRow, RowState, Tokens, VirtualList, ROW_H, TEXT_BODY};

use super::Form;
use crate::fields::Edit;
use crate::schema_filter::{marks, own_entries, toggled};
use crate::words::schema_warning;

/// The most of the list that shows before it scrolls.
const LIST_MAX_H: f32 = 320.0;
/// A row with the gap under it.
const ROW_STEP: f32 = ROW_H + 2.0;

struct Row {
    label: SharedString,
    shown: bool,
    /// A pattern shows it, so its tick cannot be taken away here.
    held: bool,
}

type Rows = Rc<RefCell<HashMap<SharedString, Row>>>;

pub(super) struct SchemaList {
    pub list: Entity<VirtualList>,
    rows: Rows,
    /// The names as the server wrote them, and as they are drawn.
    pub names: Vec<(String, String)>,
    /// The database they are the schemas of, as the host said.
    pub database: String,
    filter: Vec<String>,
    /// Indexes into the filter of the entries that no row stands for.
    pub own: Vec<usize>,
    pub warnings: Vec<&'static str>,
    pub status: DbStatus,
}

fn draw(rows: &Rows, state: &RowState, cx: &App) -> AnyElement {
    let rows = rows.borrow();
    let Some(row) = rows.get(&state.row.key) else { return div().into_any_element() };
    let fg = Tokens::of(cx).fg;
    // The row takes the press; the mark only shows the state, faded for one a pattern holds.
    let mark = check_mark(SharedString::from(format!("database-tick-{}", state.row.key)), row.shown, row.held);
    let said = format!("{}, {}", row.label, if row.shown { "shown" } else { "hidden" });
    h_flex()
        .id(state.row.key.clone())
        .role(Role::CheckBox)
        .aria_label(SharedString::from(said))
        .w_full()
        .min_w_0()
        .gap_2()
        .items_center()
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().text_size(px(TEXT_BODY)).text_color(fg).child(row.label.clone()))
        .into_any_element()
}

impl SchemaList {
    pub fn new(window: &mut Window, cx: &mut Context<Form>) -> (Self, Subscription) {
        let rows = Rows::default();
        let drawn = rows.clone();
        let list = cx.new(|cx| VirtualList::new(move |state, _, cx| draw(&drawn, state, cx), window, cx));
        let pressed = cx.subscribe_in(&list, window, |this, _, event: &ListEvent, window, cx| {
            if let ListEvent::Activate { key, .. } = event {
                this.tick(key, window, cx);
            }
        });
        let empty = Self {
            list,
            rows,
            names: Vec::new(),
            database: String::new(),
            filter: Vec::new(),
            own: Vec::new(),
            warnings: Vec::new(),
            status: DbStatus::NotRead,
        };
        (empty, pressed)
    }

    /// The height of the list: its rows, up to a screenful.
    pub fn height(&self) -> f32 {
        (self.names.len() as f32 * ROW_STEP).min(LIST_MAX_H)
    }
}

impl Form {
    /// Brings the rows up to date with what the store holds and with the draft's filter.
    pub(super) fn refresh_schemas(&mut self, cx: &mut Context<Self>) {
        let database = self.schema_database();
        let state = self.store.read(cx).state();
        let read = state.all_schemas(&self.workspace.0, &self.draft.id, &database);
        let status = read.map_or(DbStatus::NotRead, |read| read.status().clone());
        let (mut names, mut warned, mut opened) = (Vec::new(), Vec::new(), database.clone());
        if let Some(DbNodeContent::Schemas { database_name, schemas, warnings }) = read.and_then(DbRead::value) {
            names = schemas.iter().map(|schema| (schema.name.name.clone(), schema.name.display.clone())).collect();
            warned = warnings.iter().map(|warning| schema_warning(warning.code)).collect();
            // `database.schema` entries are matched with the database the server opened.
            if !database_name.name.is_empty() {
                opened = database_name.name.clone();
            }
        }
        let list = &mut self.schema_list;
        (list.status, list.warnings) = (status, warned);
        if list.names == names && list.database == opened && list.filter == self.draft.schema_filter {
            return;
        }
        (list.names, list.database, list.filter) = (names, opened, self.draft.schema_filter.clone());
        let all = || list.names.iter().map(|(name, _)| name.as_str());
        let stands = marks(&list.filter, all(), &list.database);
        list.own = own_entries(&list.filter, all(), &list.database);
        let rows = list.names.iter().zip(&stands).map(|((name, display), mark)| {
            let label = match mark.pattern {
                Some(pattern) => format!("{display} (shown by {})", ui_kit::shown_file_name(pattern)),
                None => display.clone(),
            };
            let row = Row { label: label.into(), shown: mark.shown, held: mark.pattern.is_some() };
            (SharedString::from(name.clone()), row)
        });
        *list.rows.borrow_mut() = rows.collect();
        let keys = list.names.iter().map(|(name, _)| ListRow::item(name.clone())).collect();
        list.list.update(cx, |list, cx| list.set_rows(keys, cx));
    }

    /// Ticks or unticks a schema's row.
    fn tick(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let list = &self.schema_list;
        let Some((held, shown)) = list.rows.borrow().get(name).map(|row| (row.held, row.shown)) else { return };
        if held {
            return;
        }
        let all: Vec<String> = list.names.iter().map(|(name, _)| name.clone()).collect();
        match toggled(&self.draft.schema_filter, &all, &list.database, name, !shown) {
            Ok(filter) => self.edit(Edit::Schemas(filter), window, cx),
            Err(refused) => {
                self.refused = Some(refused);
                cx.notify();
            }
        }
    }
}
