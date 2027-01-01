//! What a place in the tree is called (FUG-529): the node or object a caller asks to see, and the key of its row.

use std::fmt::Write as _;

use fugue_store::{DbNodeKey, DbObjectKind};
use gpui::SharedString;

/// A place in the tree, by exact names. `DatabaseTree::reveal` shows one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeTarget {
    Node(DbNodeKey),
    Object { id: String, database: String, schema: String, kind: DbObjectKind, name: String },
}

impl TreeTarget {
    pub fn connection(&self) -> &str {
        match self {
            Self::Node(node) => node.id(),
            Self::Object { id, .. } => id,
        }
    }

    pub(crate) fn row_key(&self) -> SharedString {
        match self {
            Self::Node(node) => node_key(node),
            Self::Object { id, database, schema, kind, name } => object_key([id, database, schema], *kind, name, 0),
        }
    }

    /// The nodes that must be open for the place to be listed, the outermost first. `database_level` is false for
    /// an engine that has its schemas directly under the connection.
    pub(crate) fn parents(&self, database_level: bool) -> Vec<DbNodeKey> {
        let nearest = match self {
            Self::Node(node) => node.parent(),
            Self::Object { id, database, schema, kind, .. } => {
                Some(DbNodeKey::Folder { id: id.clone(), database: database.clone(), schema: schema.clone(), kind: *kind })
            }
        };
        let mut out: Vec<DbNodeKey> = std::iter::successors(nearest, DbNodeKey::parent)
            .filter(|node| database_level || !matches!(node, DbNodeKey::Database { .. }))
            .collect();
        out.reverse();
        out
    }
}

/// Names come from the server and may hold anything, so each part is led by its length: two different lists of
/// names never make one key.
fn joined(tag: &str, parts: &[&str]) -> String {
    let mut key = tag.to_owned();
    for part in parts {
        let _ = write!(key, ":{}:{part}", part.len());
    }
    key
}

fn kind_tag(kind: DbObjectKind) -> &'static str {
    match kind {
        DbObjectKind::Table => "table",
        DbObjectKind::View => "view",
        DbObjectKind::MaterializedView => "materialized",
        DbObjectKind::Sequence => "sequence",
        DbObjectKind::Function => "function",
        DbObjectKind::Procedure => "procedure",
        DbObjectKind::Unknown => "unknown",
    }
}

pub(crate) fn node_key(node: &DbNodeKey) -> SharedString {
    match node {
        DbNodeKey::Connection { id } => joined("c", &[id]),
        DbNodeKey::Database { id, database } => joined("d", &[id, database]),
        DbNodeKey::Schema { id, database, schema } => joined("s", &[id, database, schema]),
        DbNodeKey::Folder { id, database, schema, kind } => joined("f", &[id, database, schema, kind_tag(*kind)]),
    }
    .into()
}

/// `again` tells apart objects that share a name, as overloaded functions do.
pub(crate) fn object_key(at: [&str; 3], kind: DbObjectKind, name: &str, again: usize) -> SharedString {
    let mut key = joined("o", &[at[0], at[1], at[2], kind_tag(kind), name]);
    if again > 0 {
        let _ = write!(key, "#{again}");
    }
    key.into()
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
