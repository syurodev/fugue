//! The rows of the tree from what the store holds (FUG-529), with no GPUI and nothing kept between two calls: the
//! connections in their two groups, and under each open one what was read (`catalog`).
//!
//! With a filter the rows are those whose name holds the text, with their parents unfolded for as long as the
//! filter lasts. It looks at what is loaded, open or not; it opens nothing and reads nothing.

use fugue_store::{DatabaseState, DbConnection, DbNodeKey, DbScope, DbStatus, DbWithheld};
use gpui::SharedString;
use ui_kit::shown_file_name;

use super::catalog::{Catalog, Show};
use super::row::{Connection, Failed, Fix, Kind, Name, Row};
use super::target::node_key;

const LOCKED: &str = "The vault is locked: only names are shown.";
const LOADING_DETAILS: &str = "Loading the details of the connections\u{2026}";
const NAMES_ONLY: &str = "Only the names were read.";
/// Said under the notes about the list, which stay. Connections that are not unfolded were not looked into.
const NO_MATCH: &str = "No match in what is loaded";

/// What stands where there are no rows to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blank {
    Reading,
    NoConnections,
}

#[derive(Debug, Default)]
pub(crate) struct Built {
    pub rows: Vec<Row>,
    pub blank: Option<Blank>,
}

/// A row for something that is said about the list as a whole.
fn about_list(what: &str, kind: Kind) -> Row {
    Row { key: format!("list:{what}").into(), depth: 0, open: None, kind }
}

pub(crate) fn name_of(exact: &str) -> Name {
    Name { exact: exact.to_owned(), shown: shown_file_name(exact).into() }
}

/// The workspace's connections, each group sorted by name.
fn sorted<'a>(state: &'a DatabaseState, workspace: &str, own: bool) -> Vec<(Name, &'a DbConnection)> {
    let of_scope = state.connections(workspace).filter(|c| (c.scope == DbScope::Workspace) == own);
    let mut out: Vec<(Name, &DbConnection)> = of_scope.map(|c| (name_of(&c.name), c)).collect();
    out.sort_by_cached_key(|(name, c)| (name.shown.to_lowercase(), c.id.clone()));
    out
}

fn said_of_list(state: &DatabaseState, workspace: &str, rows: &mut Vec<Row>) {
    let status = state.list_status(workspace);
    match state.withheld(workspace) {
        Some(DbWithheld::Locked) => rows.push(about_list("locked", Kind::Note(LOCKED.into()))),
        Some(DbWithheld::Loading) => rows.push(about_list("details", Kind::Note(LOADING_DETAILS.into()))),
        // A list that failed says why below, and offers the retry.
        Some(DbWithheld::Missing) if !matches!(status, DbStatus::Failed(_)) => {
            let failed = Failed { node: None, message: NAMES_ONLY.into(), code: String::new(), fix: Fix::Retry };
            rows.push(about_list("names", Kind::Failed(failed)));
        }
        _ => {}
    }
    if let DbStatus::Failed(failure) = status {
        let failed = Failed { node: None, message: failure.message.into(), code: failure.code.clone(), fix: Fix::Retry };
        rows.push(about_list("failed", Kind::Failed(failed)));
    }
}

pub(crate) fn build(state: &DatabaseState, workspace: &str, workspace_name: &str, filter: &str) -> Built {
    let filter = filter.trim().to_lowercase();
    let mut rows = Vec::new();
    said_of_list(state, workspace, &mut rows);
    let about = rows.len();
    let named: SharedString = match workspace_name.is_empty() {
        true => "Workspace".into(),
        false => format!("Workspace \u{b7} {}", shown_file_name(workspace_name)).into(),
    };
    // Behind a lock only the names are known: nothing unfolds.
    let withheld = state.is_withheld(workspace);
    let mut catalog = Catalog::new(state, workspace, &filter, rows);
    let mut listed = 0;
    for (own, key, title) in [(false, "group:global", SharedString::from("Global")), (true, "group:workspace", named)] {
        let group = sorted(state, workspace, own);
        if group.is_empty() {
            continue;
        }
        listed += group.len();
        let heading = catalog.rows.len();
        catalog.rows.push(Row { key: key.into(), depth: 0, open: None, kind: Kind::Group(title) });
        for (name, connection) in group {
            connection_rows(&mut catalog, name, connection, withheld);
        }
        if catalog.rows.len() == heading + 1 {
            catalog.rows.truncate(heading);
        }
    }
    let mut rows = catalog.rows;
    let blank = match (listed, state.list_status(workspace)) {
        (0, DbStatus::Loaded) => Some(Blank::NoConnections),
        // An empty list that is read again is still empty.
        (0, DbStatus::NotRead | DbStatus::Loading) if state.was_listed(workspace) => Some(Blank::NoConnections),
        (0, DbStatus::NotRead | DbStatus::Loading) => Some(Blank::Reading),
        _ => None,
    };
    if listed > 0 && !filter.is_empty() && rows.len() == about {
        rows.push(about_list("nomatch", Kind::Note(NO_MATCH.into())));
    }
    Built { rows, blank }
}

fn connection_rows(catalog: &mut Catalog, name: Name, record: &DbConnection, withheld: bool) {
    let node = DbNodeKey::Connection { id: record.id.clone() };
    let found = catalog.matches(&name.shown);
    let connection = Connection {
        id: record.id.clone(),
        name,
        color: record.color.clone(),
        engine: record.engine,
        env: record.env_label.clone(),
        busy: !withheld && catalog.busy(&node),
    };
    let row = Row { key: node_key(&node), depth: 0, open: None, kind: Kind::Connection(connection) };
    if withheld {
        if catalog.filter.is_none() || found {
            catalog.rows.push(row);
        }
        return;
    }
    let show = if catalog.filter.is_some() { Show::Matches } else { Show::All };
    catalog.unfolding(row, &node, found, show, |catalog, show| catalog.under_connection(record, &node, show));
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
