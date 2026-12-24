//! What the caret menus draw (FUG-579), built from the host's answers: the command menu as it comes, a folder's entries
//! (folders first, ignored ones hidden) and a file search (the host's order, this folder's results only, after the matching
//! top-level folders). Names are untrusted: one with a control character or newline is left out.

use fugue_hostlink::{CommandMenu, DirItem, Found};

use crate::command_text::{safe_name, MenuKind};

/// The most entries of one folder, and the most files of one search, that are listed.
const MAX_BROWSE: usize = 100;
const MAX_FOUND: usize = 50;
/// The most command rows drawn.
const MAX_COMMANDS: usize = 200;

/// What picking a row puts in the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The command's name, no slash.
    Command(String),
    /// A root-relative path.
    File(String),
    Folder(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    /// `/name`, or a file or folder name.
    pub title: String,
    /// The vendor's line about a command.
    pub detail: String,
    /// Why a disabled row cannot be picked.
    pub reason: String,
    pub disabled: bool,
    pub pick: Pick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Empty for no heading.
    pub label: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuView {
    pub kind: MenuKind,
    /// The line above the rows: the host's note, or the folder being browsed.
    pub header: String,
    pub sections: Vec<Section>,
    /// The line under the rows, or in place of them: loading, no match, a failed read.
    pub message: String,
}

impl MenuView {
    /// The rows, in the order the cursor walks them.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|s| &s.items)
    }
}

/// A line of the vendor's or host's words with control characters turned into spaces.
fn plain(text: String) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

pub(crate) fn command_view(menu: CommandMenu) -> MenuView {
    let mut left = MAX_COMMANDS;
    let mut sections = Vec::new();
    for group in menu.groups {
        let items: Vec<Item> = group
            .rows
            .into_iter()
            .filter(|r| safe_name(&r.name) && !r.name.chars().any(char::is_whitespace))
            .take(left)
            .map(|r| Item {
                key: r.key,
                title: format!("/{}", r.name),
                detail: plain(r.description),
                reason: plain(r.reason),
                disabled: r.disabled,
                pick: Pick::Command(r.name),
            })
            .collect();
        left -= items.len();
        if !items.is_empty() {
            sections.push(Section { label: plain(group.label), items });
        }
    }
    MenuView { kind: MenuKind::Slash, header: plain(menu.note), sections, message: String::new() }
}

pub(crate) fn message_view(kind: MenuKind, dir: &str, message: &str) -> MenuView {
    let header = if dir.is_empty() { "Files and folders".to_owned() } else { format!("{}/", plain(dir.to_owned())) };
    MenuView { kind, header, sections: Vec::new(), message: message.to_owned() }
}

/// 0 for a name that starts with the needle, 1 for one that holds it, `None` for neither. Case does not count.
fn tier(name: &str, needle: &str) -> Option<u8> {
    let (name, needle) = (name.to_lowercase(), needle.to_lowercase());
    if name.starts_with(&needle) {
        Some(0)
    } else {
        name.contains(&needle).then_some(1)
    }
}

/// The entries of `dir` that may be shown and match `needle`: prefix matches first, then folders first, then by name.
fn entries<'a>(listing: &'a [DirItem], needle: &str) -> Vec<&'a DirItem> {
    let mut found: Vec<(u8, bool, String, &DirItem)> = listing
        .iter()
        .filter(|e| !e.ignored && safe_name(&e.name) && !e.name.contains(['/', '\\']) && e.name != "." && e.name != "..")
        .filter_map(|e| tier(&e.name, needle).map(|t| (t, !e.is_dir, e.name.to_lowercase(), e)))
        .collect();
    found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    found.into_iter().map(|f| f.3).collect()
}

fn path_item(path: String, title: String, is_dir: bool) -> Item {
    let pick = if is_dir { Pick::Folder(path.clone()) } else { Pick::File(path.clone()) };
    let key = format!("{}:{path}", if is_dir { "d" } else { "f" });
    let title = if is_dir { format!("{title}/") } else { title };
    Item { key, title, detail: String::new(), reason: String::new(), disabled: false, pick }
}

pub(crate) fn browse_view(dir: &str, needle: &str, listing: Option<&[DirItem]>) -> MenuView {
    let Some(listing) = listing else { return message_view(MenuKind::Mention, dir, "Could not list files") };
    let found = entries(listing, needle);
    let mut view = message_view(MenuKind::Mention, dir, "");
    let join = |name: &str| if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") };
    let items: Vec<Item> = found.iter().take(MAX_BROWSE).map(|e| path_item(join(&e.name), e.name.clone(), e.is_dir)).collect();
    if items.is_empty() {
        view.message = "No matching files".to_owned();
    } else {
        if found.len() > MAX_BROWSE {
            view.message = "Type more to narrow the list".to_owned();
        }
        view.sections.push(Section { label: String::new(), items });
    }
    view
}

pub(crate) fn search_view(needle: &str, root_name: &str, found: Option<&Found>, root: Option<&[DirItem]>) -> MenuView {
    let mut view = message_view(MenuKind::Mention, "", "");
    let folders: Vec<Item> = root
        .map(|listing| entries(listing, needle))
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir)
        .map(|e| path_item(e.name.clone(), e.name.clone(), true))
        .collect();
    let files: Vec<Item> = found
        .map(|f| f.files.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|f| f.root_name == root_name && safe_name(&f.path))
        .take(MAX_FOUND)
        .map(|f| {
            // The file's name leads and its folder follows, so a long path keeps the name in view.
            let (folder, name) = f.path.rsplit_once('/').unwrap_or(("", &f.path));
            Item { detail: folder.to_owned(), ..path_item(f.path.clone(), name.to_owned(), false) }
        })
        .collect();
    for (label, items) in [("Folders", folders), ("Files", files)] {
        if !items.is_empty() {
            view.sections.push(Section { label: label.to_owned(), items });
        }
    }
    // The sections name what is listed: a general line over them would be a second heading for one list.
    if !view.sections.is_empty() {
        view.header.clear();
    }
    view.message = match found {
        None => "Could not search files",
        // Not "no match" while something was never looked at.
        Some(_) if root.is_none() => "Could not list folders",
        Some(f) if f.truncated => "Some files are not indexed",
        Some(_) if view.sections.is_empty() => "No matching files",
        Some(_) => "",
    }
    .to_owned();
    view
}
