//! Which modules have a view, and what a rail press does (FUG-448).
//!
//! `has_view` is the one place that says a module is in this version. The rail, the Empty slot's offers, the palette and
//! the slot's body all ask it, so a module ticket turns its kind on here and they follow; until then nothing offers it
//! (FUG-573: no dead control).

use fugue_store::SlotKind;

/// True for a kind this version can draw.
pub(crate) fn has_view(kind: SlotKind) -> bool {
    use SlotKind::{Accounts, Code, Database, Empty, Inbox, Session, Subagents, Vault};
    matches!(kind, Session | Inbox | Accounts | Vault | Subagents | Code | Database | Empty)
}

/// What the sidebar shows. Inbox, Accounts, Vault, Teams and SSH have no sidebar of their own and leave it as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Sessions,
    Workitems,
    Api,
    Database,
    ArgoCd,
}

impl Section {
    /// The section the rail item of this kind selects, if it has one.
    pub(crate) fn of(kind: SlotKind) -> Option<Self> {
        match kind {
            SlotKind::Session => Some(Self::Sessions),
            SlotKind::Workitems => Some(Self::Workitems),
            SlotKind::Api => Some(Self::Api),
            SlotKind::Database => Some(Self::Database),
            SlotKind::ArgoCd => Some(Self::ArgoCd),
            _ => None,
        }
    }

    /// True for a section this version can draw; the others are never selected, so a module whose slot comes before its
    /// sidebar leaves the sidebar as it is.
    pub(crate) fn has_view(self) -> bool {
        matches!(self, Self::Sessions | Self::Database)
    }
}

/// What a press on a rail item leaves behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Press {
    pub(crate) section: Section,
    pub(crate) sidebar_open: bool,
    /// The item's module is opened or focused in a slot.
    pub(crate) open_slot: bool,
}

/// The press of the rail item of `kind`. As in Electron, an item with a sidebar section shows it and brings its slot
/// forward; pressed again while that slot is the active one and the sidebar shows the section, it hides the sidebar.
pub(crate) fn press(kind: SlotKind, section: Section, sidebar_open: bool, active: SlotKind) -> Press {
    match Section::of(kind) {
        Some(own) if own.has_view() => {
            let hide = own == section && sidebar_open && active == kind;
            Press { section: own, sidebar_open: !hide, open_slot: !hide }
        }
        own => Press { section: own.unwrap_or(section), sidebar_open, open_slot: true },
    }
}

/// The palette's "Open" command: a press of the item that never hides anything.
pub(crate) fn command(kind: SlotKind, section: Section, sidebar_open: bool, active: SlotKind) -> Press {
    let next = press(kind, section, sidebar_open, active);
    match next.open_slot {
        true => next,
        false => Press { sidebar_open: true, open_slot: true, ..next },
    }
}

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;
