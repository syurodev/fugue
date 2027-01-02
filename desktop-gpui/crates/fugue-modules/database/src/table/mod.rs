//! Table workbench types and `ui_kit::GridSource` adapter (FUG-531).

pub mod format;
#[cfg(test)]
mod model_tests;
mod snapshot;
mod tabs;
mod view;

use std::collections::HashSet;
use std::sync::Arc;

use fugue_store::{
    DbIdent, DbObjectKind, DbResultColumn, DbRow, DbSort, DbTableDescription, DbTableKey, DbTableSession, DbTableStatus, DbValueKind,
};
use gpui::SharedString;
use ui_kit::{shown_file_name, CellTone, ColumnHead, GridCell, GridSource, SortOrder};

pub use tabs::{TableTabs, TableTabsEvent};

/// Identity of an opened table, view, or materialized view (from the tree or an FK jump).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableTarget {
    pub connection_id: String,
    pub database: DbIdent,
    pub schema: DbIdent,
    pub object: DbIdent,
    pub kind: DbObjectKind,
}

impl TableTarget {
    pub fn key(&self, owner: u64, workspace_id: &str) -> DbTableKey {
        DbTableKey {
            owner,
            workspace_id: workspace_id.to_owned(),
            connection_id: self.connection_id.clone(),
            database: self.database.name.clone(),
            schema: self.schema.name.clone(),
            object: self.object.name.clone(),
        }
    }

    /// Unique key for `ClosableTabs` within a slot (one tab per connection, database, schema, object).
    pub fn tab_key(&self) -> SharedString {
        format!("{}\x1f{}\x1f{}\x1f{}", self.connection_id, self.database.name, self.schema.name, self.object.name).into()
    }

    pub fn display_name(&self) -> SharedString {
        shown_file_name(&self.object.display).into()
    }

    pub fn qualified_display(&self) -> SharedString {
        let schema = shown_file_name(&self.schema.display);
        let obj = shown_file_name(&self.object.display);
        if schema.is_empty() {
            obj.into()
        } else {
            format!("{schema}.{obj}").into()
        }
    }
}

/// Incremental snapshot backing `ui_kit::DataGrid` so paging 500 rows at a time stays O(page).
#[derive(Default)]
pub struct TableGridSource {
    generation: u64,
    columns: Arc<Vec<DbResultColumn>>,
    column_display: Vec<String>,
    numeric_cols: Vec<bool>,
    sort_col: Option<usize>,
    sort_order: Option<SortOrder>,
    fk_columns: HashSet<String>,
    description: Option<Arc<DbTableDescription>>,
    rows: Arc<Vec<Arc<DbRow>>>,
    status: ui_kit::GridStatus,
}

/// Shared `Arc` snapshot extracted from `DbTableSession` so `cx` borrows never overlap and rows are not copied.
pub struct TableSync {
    generation: u64,
    replace: bool,
    columns: Arc<Vec<DbResultColumn>>,
    rows: Arc<Vec<Arc<DbRow>>>,
    description: Option<Arc<DbTableDescription>>,
    sort: Option<DbSort>,
    status: DbTableStatus,
}

impl TableGridSource {
    pub fn snapshot(session: &DbTableSession, known_gen: u64) -> TableSync {
        let replace = known_gen != session.generation;
        TableSync {
            generation: session.generation,
            replace,
            columns: Arc::clone(&session.columns),
            rows: Arc::clone(&session.rows),
            description: session.description.clone(),
            sort: session.sort,
            status: session.status.clone(),
        }
    }

    pub fn apply_sync(&mut self, sync: TableSync) {
        if sync.replace || !Arc::ptr_eq(&self.columns, &sync.columns) {
            self.generation = sync.generation;
            self.columns = sync.columns;
            self.column_display = self.columns.iter().map(|c| shown_file_name(&c.name)).collect();
            self.numeric_cols = self.columns.iter().map(|c| format::is_numeric_type(&c.type_name)).collect();
        }
        self.rows = sync.rows;
        self.description = sync.description;
        self.rebuild_fk_columns();
        self.update_sort(sync.sort);
        self.status = match &sync.status {
            DbTableStatus::Opening | DbTableStatus::Loading => ui_kit::GridStatus::Loading,
            DbTableStatus::LoadingMore => ui_kit::GridStatus::LoadingMore,
            DbTableStatus::Ready => ui_kit::GridStatus::Ready,
            DbTableStatus::Failed(f) if self.rows.is_empty() => ui_kit::GridStatus::Failed(f.message.into()),
            DbTableStatus::Failed(f) => ui_kit::GridStatus::FailedMore(f.message.into()),
            DbTableStatus::StatementError(_) => ui_kit::GridStatus::Ready,
        };
    }

    /// Drops every reference to rows, columns, and table description (e.g. on vault lock or tab close).
    pub fn clear(&mut self) {
        self.generation += 1;
        self.columns = Arc::new(Vec::new());
        self.column_display.clear();
        self.numeric_cols.clear();
        self.sort_col = None;
        self.sort_order = None;
        self.fk_columns.clear();
        self.description = None;
        self.rows = Arc::new(Vec::new());
        self.status = ui_kit::GridStatus::Ready;
    }

    /// Loads rows directly for unit tests and the ES-E01 50,000-row benchmark.
    #[cfg(test)]
    pub fn set_test_data(&mut self, columns: Vec<DbResultColumn>, rows: Vec<DbRow>, desc: Option<DbTableDescription>) {
        self.generation += 1;
        self.column_display = columns.iter().map(|c| shown_file_name(&c.name)).collect();
        self.numeric_cols = columns.iter().map(|c| format::is_numeric_type(&c.type_name)).collect();
        self.columns = Arc::new(columns);
        self.rows = Arc::new(rows.into_iter().map(Arc::new).collect());
        self.description = desc.map(Arc::new);
        self.rebuild_fk_columns();
        self.status = ui_kit::GridStatus::Ready;
    }

    fn rebuild_fk_columns(&mut self) {
        self.fk_columns.clear();
        if let Some(desc) = &self.description {
            for fk in desc.foreign_keys.iter().filter(|fk| fk.outgoing) {
                for col in &fk.columns {
                    self.fk_columns.insert(col.name.clone());
                }
            }
        }
    }

    fn update_sort(&mut self, sort: Option<DbSort>) {
        let (Some(sort), Some(desc)) = (sort, &self.description) else {
            (self.sort_col, self.sort_order) = (None, None);
            return;
        };
        let target_name = desc.columns.get(sort.column_index as usize).map(|c| c.name.name.as_str());
        self.sort_col = target_name.and_then(|name| self.columns.iter().position(|c| c.name == name));
        self.sort_order = self.sort_col.map(|_| if sort.desc { SortOrder::Descending } else { SortOrder::Ascending });
    }

    pub fn result_column(&self, col: usize) -> Option<&DbResultColumn> {
        self.columns.get(col)
    }

    pub fn row(&self, row: usize) -> Option<&DbRow> {
        self.rows.get(row).map(Arc::as_ref)
    }

    pub fn description(&self) -> Option<&DbTableDescription> {
        self.description.as_deref()
    }

    pub fn columns_slice(&self) -> &[DbResultColumn] {
        &self.columns
    }
}

impl GridSource for TableGridSource {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn rows(&self) -> usize {
        self.rows.len()
    }

    fn columns(&self) -> usize {
        self.columns.len()
    }

    fn column(&self, col: usize) -> ColumnHead<'_> {
        let Some(c) = self.columns.get(col) else { return ColumnHead::default() };
        let name = self.column_display.get(col).map_or(c.name.as_str(), String::as_str);
        ColumnHead {
            name,
            detail: (!c.type_name.is_empty()).then_some(c.type_name.as_str()),
            sort: (self.sort_col == Some(col)).then_some(self.sort_order).flatten(),
            numeric: self.numeric_cols.get(col).copied().unwrap_or(false),
        }
    }

    fn cell(&self, row: usize, col: usize) -> GridCell<'_> {
        let Some(db_row) = self.rows.get(row) else { return GridCell::new("", CellTone::Null) };
        let Some(value) = db_row.cells.get(col) else { return GridCell::new("", CellTone::Null) };
        let may_jump =
            self.columns.get(col).is_some_and(|c| value.kind != DbValueKind::Null && !value.truncated && self.fk_columns.contains(&c.name))
                && format::cell_can_jump(self.description.as_deref(), db_row, col, &self.columns);
        format::format_cell(value, may_jump)
    }

    fn status(&self) -> ui_kit::GridStatus {
        self.status.clone()
    }
}
