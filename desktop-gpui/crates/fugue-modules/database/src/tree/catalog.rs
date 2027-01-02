//! What is under a connection (FUG-529): databases, schemas, folders and objects, each level from what was read for
//! its parent, with a node's own loading, failure, emptiness and warnings as rows in place.

use std::collections::{HashMap, HashSet};

use fugue_store::{
    database_warning_text, DatabaseState, DbAuth, DbConnection, DbEngine, DbIdent, DbNodeContent, DbNodeKey, DbObject, DbSaveMode,
    DbSchema, DbStatus, DbWarning, DbWarningCode,
};
use gpui::SharedString;

use super::build::name_of;
use super::row::{Failed, Fix, Kind, Name, Node, Object, Row, FOLDERS};
use super::target::{node_key, object_key};
use crate::engines::engine;

const DEFAULT_DATABASE: &str = "Default database";
const NOT_READ: &str = "Not read yet.";
const NO_SCHEMAS: &str = "No schemas shown";
const NO_OBJECTS: &str = "No objects";
const CUT: &str = "More exist than are shown";
const OTHER_KINDS: &str = "Some objects are of a kind this version does not show.";
const NO_MYSQL: &str = "Browsing MySQL is not available yet.";

/// Which rows of a level are wanted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Show {
    /// As the tree stands: what is under an open node.
    All,
    /// What the filter finds, in open and closed nodes alike.
    Matches,
}

pub(crate) struct Catalog<'a> {
    state: &'a DatabaseState,
    workspace: &'a str,
    /// Lower case; `None` with no filter.
    pub filter: Option<&'a str>,
    pub rows: Vec<Row>,
}

/// A name the server sent, as it is drawn.
fn server_name(ident: &DbIdent) -> Name {
    Name { exact: ident.name.clone(), shown: ui_kit::shown_file_name(&ident.display).into() }
}

/// A record that saves no password is asked for one; another that says one is needed is to be edited.
fn fix_for(code: &str, record: &DbConnection) -> Fix {
    let refused = matches!(code, "database.password_required" | "database.auth_failed");
    if refused && record.save_mode == DbSaveMode::Never && record.auth != DbAuth::NoAuth {
        Fix::Password
    } else if code == "database.password_required" {
        Fix::Edit
    } else {
        Fix::Retry
    }
}

/// The warnings that name no entry of a list, as one row for each code: what its key starts with and its words.
fn list_notes<'w>(warnings: impl Iterator<Item = &'w DbWarning>) -> Vec<(String, &'static str)> {
    let mut codes: Vec<DbWarningCode> = Vec::new();
    for warning in warnings {
        if !codes.contains(&warning.code) {
            codes.push(warning.code);
        }
    }
    let note = |code| match code {
        DbWarningCode::Truncated => ("cut".to_owned(), CUT),
        code => (format!("warning:{code:?}"), database_warning_text(code)),
    };
    codes.into_iter().map(note).collect()
}

fn joined(notes: impl Iterator<Item = DbWarningCode>) -> Option<SharedString> {
    let mut words: Vec<&str> = Vec::new();
    for code in notes {
        let text = database_warning_text(code);
        if !words.contains(&text) {
            words.push(text);
        }
    }
    (!words.is_empty()).then(|| words.join(" ").into())
}

impl<'a> Catalog<'a> {
    pub fn new(state: &'a DatabaseState, workspace: &'a str, filter: &'a str, rows: Vec<Row>) -> Self {
        Self { state, workspace, filter: (!filter.is_empty()).then_some(filter), rows }
    }

    pub fn matches(&self, shown: &str) -> bool {
        self.filter.is_some_and(|filter| shown.to_lowercase().contains(filter))
    }

    /// Read again while what was read stays, or asked to be.
    pub fn busy(&self, node: &DbNodeKey) -> bool {
        let read = self.state.node(self.workspace, node);
        read.is_some_and(|read| *read.status() == DbStatus::Loading && read.value().is_some())
            || self.state.is_refreshing(self.workspace, node)
    }

    fn push(&mut self, key: String, depth: u16, kind: Kind) {
        self.rows.push(Row { key: key.into(), depth, open: None, kind });
    }

    /// `row` with what is under it. `under` adds the rows of a level one deeper.
    ///
    /// With a filter, a node over a match is listed unfolded and offers no fold, and one that only matches itself
    /// is as it stands; any other is left out.
    pub fn unfolding(&mut self, mut row: Row, node: &DbNodeKey, found: bool, show: Show, under: impl Fn(&mut Self, Show)) {
        let open = self.state.is_open(self.workspace, node);
        if show == Show::Matches {
            let at = self.rows.len();
            self.rows.push(row);
            under(self, Show::Matches);
            if self.rows.len() > at + 1 {
                return;
            }
            if !found {
                self.rows.truncate(at);
                return;
            }
            self.rows[at].open = Some(open);
        } else {
            row.open = Some(open);
            self.rows.push(row);
        }
        if open {
            under(self, Show::All);
        }
    }

    /// The node's content, after what is to be said of its read.
    fn content(&mut self, record: &DbConnection, node: &DbNodeKey, depth: u16, show: Show) -> Option<&'a DbNodeContent> {
        let read = self.state.node(self.workspace, node);
        let value = read.and_then(|read| read.value());
        if show == Show::Matches {
            return value;
        }
        let key = node_key(node);
        match read.map(|read| read.status()) {
            // The host cannot list this at all: nothing the person does changes that, so no button says it would.
            Some(DbStatus::Failed(failure)) if failure.code == "unimplemented" => {
                let words = if record.engine == DbEngine::MySql { NO_MYSQL } else { failure.message };
                self.push(format!("failed:{key}"), depth, Kind::Note(words.into()));
            }
            Some(DbStatus::Failed(failure)) => {
                let fix = fix_for(&failure.code, record);
                let failed = Failed { node: Some(node.clone()), message: failure.message.into(), code: failure.code.clone(), fix };
                self.push(format!("failed:{key}"), depth, Kind::Failed(failed));
            }
            Some(DbStatus::Loading) if value.is_none() => self.push(format!("wait:{key}"), depth, Kind::Loading),
            None | Some(DbStatus::NotRead) if value.is_none() => {
                let failed = Failed { node: Some(node.clone()), message: NOT_READ.into(), code: String::new(), fix: Fix::Retry };
                self.push(format!("unread:{key}"), depth, Kind::Failed(failed));
            }
            _ => {}
        }
        value
    }

    pub fn under_connection(&mut self, record: &DbConnection, node: &DbNodeKey, show: Show) {
        match self.content(record, node, 1, show) {
            Some(DbNodeContent::Databases(listed)) if listed.is_empty() => self.database(record, None, 1, show),
            Some(DbNodeContent::Databases(listed)) => {
                let mut sorted: Vec<&DbIdent> = listed.iter().collect();
                sorted.sort_by_cached_key(|ident| ident.display.to_lowercase());
                for ident in sorted {
                    self.database(record, Some(ident), 1, show);
                }
            }
            // Schemas directly under the connection, as MySQL has them.
            Some(content) => self.schemas(record, "", content, 1, show),
            // A user may connect and not be allowed to list: the database the server opens is still there.
            None => {
                let status = self.state.node(self.workspace, node).map(|read| read.status());
                let refused = matches!(status, Some(DbStatus::Failed(failure)) if failure.code == "database.query_failed");
                if refused && engine(record.engine).database_level {
                    self.database(record, None, 1, show);
                }
            }
        }
    }

    /// `listed` is `None` for the database the server opens by default, where the host listed none.
    fn database(&mut self, record: &DbConnection, listed: Option<&DbIdent>, depth: u16, show: Show) {
        let database = listed.map_or_else(String::new, |ident| ident.name.clone());
        let node = DbNodeKey::Database { id: record.id.clone(), database: database.clone() };
        let name = match listed {
            Some(ident) => server_name(ident),
            None => match self.state.node(self.workspace, &node).and_then(|read| read.value()) {
                Some(DbNodeContent::Schemas { database_name, .. }) if !database_name.name.is_empty() => server_name(database_name),
                _ => name_of(DEFAULT_DATABASE),
            },
        };
        let found = self.matches(&name.shown);
        let busy = self.busy(&node);
        let entry = Node { node: node.clone(), name, blocked: false, note: None, busy };
        let row = Row { key: node_key(&node), depth, open: None, kind: Kind::Node(entry) };
        self.unfolding(row, &node, found, show, |catalog, show| {
            if let Some(content) = catalog.content(record, &node, depth + 1, show) {
                catalog.schemas(record, &database, content, depth + 1, show);
            }
        });
    }

    fn schemas(&mut self, record: &DbConnection, database: &str, content: &DbNodeContent, depth: u16, show: Show) {
        let DbNodeContent::Schemas { schemas, warnings, .. } = content else { return };
        for schema in schemas {
            self.schema(record, database, schema, warnings, depth, show);
        }
        if show == Show::All {
            let key = node_key(&DbNodeKey::Database { id: record.id.clone(), database: database.to_owned() });
            if schemas.is_empty() {
                self.push(format!("empty:{key}"), depth, Kind::Note(NO_SCHEMAS.into()));
            }
            for (what, words) in list_notes(warnings.iter().filter(|w| w.schema.is_empty() && w.object.is_empty())) {
                self.push(format!("{what}:{key}"), depth, Kind::Note(words.into()));
            }
        }
    }

    fn schema(&mut self, record: &DbConnection, database: &str, schema: &DbSchema, warnings: &[DbWarning], depth: u16, show: Show) {
        let node = DbNodeKey::Schema { id: record.id.clone(), database: database.to_owned(), schema: schema.name.name.clone() };
        let name = server_name(&schema.name);
        let found = self.matches(&name.shown);
        let own = warnings.iter().filter(|w| w.object.is_empty() && !w.schema.is_empty() && w.schema == schema.name.display);
        let blocked = !schema.accessible;
        let entry = Node { node: node.clone(), name, blocked, note: joined(own.map(|w| w.code)), busy: !blocked && self.busy(&node) };
        let row = Row { key: node_key(&node), depth, open: None, kind: Kind::Node(entry) };
        if blocked {
            if show == Show::All || found {
                self.rows.push(row);
            }
            return;
        }
        self.unfolding(row, &node, found, show, |catalog, show| {
            if let Some(DbNodeContent::Objects { objects, warnings }) = catalog.content(record, &node, depth + 1, show) {
                catalog.objects(&node, &schema.name, objects, warnings, depth + 1, show);
            }
        });
    }

    fn objects(
        &mut self,
        schema: &DbNodeKey,
        schema_ident: &DbIdent,
        objects: &[DbObject],
        warnings: &[DbWarning],
        depth: u16,
        show: Show,
    ) {
        let shown = schema_ident.display.as_str();
        let DbNodeKey::Schema { id, database, schema: exact } = schema else { return };
        let db_ident = match self
            .state
            .node(self.workspace, &DbNodeKey::Database { id: id.clone(), database: database.clone() })
            .and_then(|r| r.value())
        {
            Some(DbNodeContent::Schemas { database_name, .. }) if database.is_empty() && !database_name.name.is_empty() => {
                // Keep `name` empty so the fallback node routes through the connection's default database.
                DbIdent { name: String::new(), display: database_name.display.clone() }
            }
            _ => DbIdent::of(database.clone()),
        };
        // A warning that names an object is of its row. There may be as many as there are objects.
        let mut of_object: HashMap<&str, Vec<DbWarningCode>> = HashMap::new();
        for warning in warnings.iter().filter(|w| !w.object.is_empty() && w.code != DbWarningCode::Truncated) {
            if warning.schema.is_empty() || warning.schema == shown {
                of_object.entry(&warning.object).or_default().push(warning.code);
            }
        }
        for (kind, _, _) in FOLDERS {
            let mut of_kind = objects.iter().filter(|object| object.kind == kind).peekable();
            if of_kind.peek().is_none() {
                continue;
            }
            let node = DbNodeKey::Folder { id: id.clone(), database: database.clone(), schema: exact.clone(), kind };
            let count = of_kind.clone().count();
            let row = Row { key: node_key(&node), depth, open: None, kind: Kind::Folder { node: node.clone(), kind, count } };
            // Names met so far, to tell apart the rows of overloaded functions.
            let mut seen: HashSet<(&str, usize)> = HashSet::new();
            let of_kind: Vec<(&DbObject, usize)> = of_kind
                .map(|object| {
                    let again = (0..).find(|again| seen.insert((object.name.name.as_str(), *again))).unwrap_or(0);
                    (object, again)
                })
                .collect();
            self.unfolding(row, &node, false, show, |catalog, show| {
                for (object, again) in &of_kind {
                    let name = server_name(&object.name);
                    if show == Show::Matches && !catalog.matches(&name.shown) {
                        continue;
                    }
                    let key = object_key([id, database, exact], kind, &object.name.name, *again);
                    let note = of_object.get(object.name.display.as_str()).and_then(|codes| joined(codes.iter().copied()));
                    let object = Object { id: id.clone(), database: db_ident.clone(), schema: schema_ident.clone(), kind, name, note };
                    catalog.rows.push(Row { key, depth: depth + 1, open: None, kind: Kind::Object(object) });
                }
            });
        }
        if show == Show::All {
            let key = node_key(schema);
            if objects.is_empty() {
                self.push(format!("empty:{key}"), depth, Kind::Note(NO_OBJECTS.into()));
            }
            if objects.iter().any(|object| FOLDERS.iter().all(|(kind, ..)| *kind != object.kind)) {
                self.push(format!("other:{key}"), depth, Kind::Note(OTHER_KINDS.into()));
            }
            let about = warnings.iter().filter(|w| w.object.is_empty() && (w.schema.is_empty() || w.schema == shown));
            for (what, words) in list_notes(about) {
                self.push(format!("{what}:{key}"), depth, Kind::Note(words.into()));
            }
        }
    }
}
