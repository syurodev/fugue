//! One row of the tree as data (FUG-529): what it stands for and what it says. `build` makes the rows, `draw`
//! draws them.

use fugue_store::{DbEngine, DbNodeKey, DbObjectKind};
use gpui::SharedString;
use gpui_kit_assets::IconName as Lucide;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub key: SharedString,
    pub depth: u16,
    /// `Some(open)` for a row that a press folds and unfolds.
    pub open: Option<bool>,
    pub kind: Kind,
}

/// A name as the host knows it and as it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Name {
    /// Exact, which is what Copy Name gives.
    pub exact: String,
    /// One line, with what would hide or turn text written out.
    pub shown: SharedString,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Connection {
    pub id: String,
    pub name: Name,
    pub color: String,
    pub engine: DbEngine,
    pub env: String,
    /// It is read again while what it held stays.
    pub busy: bool,
}

/// A database or a schema.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub node: DbNodeKey,
    pub name: Name,
    /// The user may not use this schema: it does not unfold.
    pub blocked: bool,
    /// What a read could not see of it.
    pub note: Option<SharedString>,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Object {
    pub id: String,
    pub kind: DbObjectKind,
    pub name: Name,
    pub note: Option<SharedString>,
}

/// What puts right a read that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fix {
    Retry,
    /// The connection keeps no password: it is typed now.
    Password,
    /// The saved password is not there: the connection is edited.
    Edit,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Failed {
    /// `None` for the list of connections.
    pub node: Option<DbNodeKey>,
    pub message: SharedString,
    /// The host's code, empty where there is none.
    pub code: String,
    pub fix: Fix,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Group(SharedString),
    Connection(Connection),
    Node(Node),
    Folder {
        node: DbNodeKey,
        kind: DbObjectKind,
        count: usize,
    },
    Object(Object),
    Loading,
    Failed(Failed),
    /// Nothing in it, a cut list, what a lock or a permission keeps back.
    Note(SharedString),
}

impl Row {
    /// The cursor stops on it.
    pub fn selectable(&self) -> bool {
        !matches!(self.kind, Kind::Group(_) | Kind::Loading | Kind::Note(_))
    }

    /// The node a press folds, and a refresh reads again.
    pub fn node(&self) -> Option<DbNodeKey> {
        match &self.kind {
            Kind::Connection(c) => Some(DbNodeKey::Connection { id: c.id.clone() }),
            Kind::Node(n) => Some(n.node.clone()),
            Kind::Folder { node, .. } => Some(node.clone()),
            _ => None,
        }
    }

    /// The connection it is of, for a row that names something.
    pub fn connection_id(&self) -> Option<&str> {
        match &self.kind {
            Kind::Connection(c) => Some(&c.id),
            Kind::Node(n) => Some(n.node.id()),
            Kind::Folder { node, .. } => Some(node.id()),
            Kind::Object(o) => Some(&o.id),
            _ => None,
        }
    }

    /// What Copy Name copies.
    pub fn exact_name(&self) -> Option<&str> {
        match &self.kind {
            Kind::Connection(c) => Some(&c.name.exact),
            Kind::Node(n) => Some(&n.name.exact),
            Kind::Object(o) => Some(&o.name.exact),
            _ => None,
        }
    }
}

/// The folders of a schema in the order they are listed, each with its words and its icon. An object takes the
/// icon of its folder.
pub(crate) const FOLDERS: [(DbObjectKind, &str, Lucide); 6] = [
    (DbObjectKind::Table, "Tables", Lucide::Table),
    (DbObjectKind::View, "Views", Lucide::Eye),
    (DbObjectKind::MaterializedView, "Materialized Views", Lucide::Layers),
    (DbObjectKind::Sequence, "Sequences", Lucide::ListOrdered),
    (DbObjectKind::Function, "Functions", Lucide::SquareFunction),
    (DbObjectKind::Procedure, "Procedures", Lucide::Workflow),
];

pub(crate) fn folder(kind: DbObjectKind) -> (&'static str, Lucide) {
    let found = FOLDERS.iter().find(|(of, ..)| *of == kind);
    found.map_or(("Objects", Lucide::Table), |(_, words, icon)| (words, *icon))
}
