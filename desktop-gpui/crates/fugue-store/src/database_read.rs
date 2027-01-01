//! The words of the Database state (FUG-528): how far a read is, and the key of a tree node.
//!
//! What to keep: a slot takes an answer only when the answer's ticket is its own. Each new read of a slot
//! takes a new ticket, so an older answer finds nobody. A slot keeps its value while it is read again and
//! when that read fails.

use fugue_hostlink::DbObjectKind;

use crate::database_errors::DbFailure;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DbStatus {
    #[default]
    NotRead,
    Loading,
    Loaded,
    Failed(DbFailure),
}

/// One thing that is read from the host.
pub struct DbRead<T> {
    pub(crate) status: DbStatus,
    pub(crate) value: Option<T>,
    /// The read that is waited for; 0 when none.
    pub(crate) ticket: u64,
    /// Something changed while this was read (a refresh, a password, the vault): read once more when the answer is in.
    pub(crate) again: bool,
    /// The ticket of the newest read begun, kept after it ends: what that read brings is newer than an older list.
    pub(crate) begun: u64,
}

impl<T> Default for DbRead<T> {
    fn default() -> Self {
        Self { status: DbStatus::NotRead, value: None, ticket: 0, again: false, begun: 0 }
    }
}

impl<T> DbRead<T> {
    pub fn status(&self) -> &DbStatus {
        &self.status
    }

    /// What was read last. It stays while it is read again and when that fails.
    pub fn value(&self) -> Option<&T> {
        self.value.as_ref()
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.status == DbStatus::Loading
    }

    pub(crate) fn takes(&self, ticket: u64) -> bool {
        ticket != 0 && self.ticket == ticket
    }

    /// `ticket` 0 is a read that waits for another one (a connection node for its connection).
    pub(crate) fn begin(&mut self, ticket: u64) {
        (self.status, self.ticket, self.again) = (DbStatus::Loading, ticket, false);
        self.begun = self.begun.max(ticket);
    }

    pub(crate) fn set(&mut self, value: T) {
        (self.status, self.value, self.ticket, self.again) = (DbStatus::Loaded, Some(value), 0, false);
    }

    pub(crate) fn fail(&mut self, failure: DbFailure) {
        (self.status, self.ticket, self.again) = (DbStatus::Failed(failure), 0, false);
    }
}

/// A node of the tree by exact names, so that one can be opened without its parents having been read. A
/// `database` of `""` is the one the server opens by default, and the one MySQL schemas hang under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DbNodeKey {
    Connection {
        id: String,
    },
    Database {
        id: String,
        database: String,
    },
    Schema {
        id: String,
        database: String,
        schema: String,
    },
    /// The objects of one kind in a schema. It is read with its schema and is only open or closed.
    Folder {
        id: String,
        database: String,
        schema: String,
        kind: DbObjectKind,
    },
}

impl DbNodeKey {
    pub fn id(&self) -> &str {
        match self {
            Self::Connection { id } | Self::Database { id, .. } | Self::Schema { id, .. } | Self::Folder { id, .. } => id,
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self.clone() {
            Self::Connection { .. } => None,
            Self::Database { id, .. } => Some(Self::Connection { id }),
            Self::Schema { id, database, .. } => Some(Self::Database { id, database }),
            Self::Folder { id, database, schema, .. } => Some(Self::Schema { id, database, schema }),
        }
    }

    /// True when `other` is this node or below it.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        std::iter::successors(Some(other.clone()), Self::parent).any(|key| key == *self)
    }
}
