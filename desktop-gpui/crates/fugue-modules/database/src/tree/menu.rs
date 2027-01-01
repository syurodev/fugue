//! The menu of a row. What cannot be done with it is left out.

use gpui_kit_assets::IconName as Lucide;
use ui_kit::{MenuEntry, MenuItem};

use super::row::{Kind, Row};

pub(crate) const REFRESH: &str = "refresh";
pub(crate) const EDIT: &str = "edit";
pub(crate) const DUPLICATE: &str = "duplicate";
pub(crate) const COPY_NAME: &str = "copy-name";
pub(crate) const DELETE: &str = "delete";

fn item(id: &'static str, label: &'static str, icon: Lucide) -> MenuEntry {
    MenuItem::new(id, label).icon(icon).into()
}

/// `withheld`: only names are known, so nothing is read or changed. No entries for a row with no menu.
pub(crate) fn entries(row: &Row, withheld: bool) -> Vec<MenuEntry> {
    let refresh = || item(REFRESH, "Refresh", Lucide::RefreshCw);
    let copy = || item(COPY_NAME, "Copy Name", Lucide::Copy);
    match &row.kind {
        Kind::Connection(_) if withheld => vec![copy()],
        Kind::Connection(_) => vec![
            refresh(),
            item(EDIT, "Edit", Lucide::Pencil),
            item(DUPLICATE, "Duplicate", Lucide::CopyPlus),
            copy(),
            MenuEntry::Separator,
            MenuItem::new(DELETE, "Delete\u{2026}").icon(Lucide::Trash).destructive().into(),
        ],
        Kind::Node(node) if node.blocked || withheld => vec![copy()],
        Kind::Node(_) => vec![refresh(), copy()],
        // A folder has no name of the server's.
        Kind::Folder { .. } => vec![refresh()],
        Kind::Object(_) => vec![copy()],
        _ => Vec::new(),
    }
}
