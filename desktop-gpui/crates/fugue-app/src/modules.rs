//! Which modules have a view, and what a rail press does (FUG-448).
//!
//! `has_view` is the one place that says a module is in this version. The rail, the Empty slot's offers, the palette and
//! the slot's body all ask it, so a module ticket turns its kind on here and they follow; until then nothing offers it
//! (FUG-573: no dead control).

use fugue_store::SlotKind;

/// True for a kind this version can draw.
pub(crate) fn has_view(kind: SlotKind) -> bool {
    matches!(kind, SlotKind::Session | SlotKind::Inbox | SlotKind::Accounts | SlotKind::Vault | SlotKind::Subagents | SlotKind::Empty)
}

/// True for a rail item this version shows. Files is a sidebar section with no slot of its own, so it waits for the
/// section and not for the File slot, which files are opened in.
pub(crate) fn in_rail(kind: SlotKind) -> bool {
    match kind {
        SlotKind::File => Section::Files.has_view(),
        _ => has_view(kind),
    }
}

/// What the sidebar shows. Inbox, Accounts, Vault, Teams and SSH have no sidebar of their own and leave it as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Sessions,
    Files,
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
            SlotKind::File => Some(Self::Files),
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
        matches!(self, Self::Sessions)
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

/// The press of the rail item of `kind` (the palette's "Open" commands press it too). As in Electron, Sessions and Files
/// switch the sidebar and hide it when pressed again; Sessions also brings its slot forward, so it hides the sidebar only
/// when a Session slot is already the active one. Files has no slot of its own.
pub(crate) fn press(kind: SlotKind, section: Section, sidebar_open: bool, active: SlotKind) -> Press {
    let own = Section::of(kind);
    let same = own == Some(section) && sidebar_open;
    match own {
        Some(Section::Files) => Press { section: Section::Files, sidebar_open: !same, open_slot: false },
        Some(Section::Sessions) => {
            let hide = same && active == SlotKind::Session;
            Press { section: Section::Sessions, sidebar_open: !hide, open_slot: !hide }
        }
        _ => Press { section: own.unwrap_or(section), sidebar_open, open_slot: true },
    }
}

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;
