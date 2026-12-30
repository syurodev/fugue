//! What the slot says, worked out from values alone.

use fugue_store::{CodeTab, FileBody, FileRead};
use gpui_kit_assets::IconName as Lucide;

/// The name of a path: its last part, the whole when it has none.
pub(crate) fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(path)
}

/// `text` as it may be shown: without the characters that would hide or reorder it, so that a name cannot pass for
/// another. Copying and opening keep the real bytes.
pub(crate) fn plain(text: &str) -> String {
    text.chars().filter(|c| !ui_kit::is_hidden_char(*c)).collect()
}

/// What a tab says of its file: the whole path once read, else its root and the path under it.
pub(crate) fn detail(tab: &CodeTab, resolved: Option<&str>, home: &str) -> String {
    let full = match resolved {
        Some(full) => at_home(full, home),
        None if tab.root.is_empty() => at_home(&tab.path, home),
        None => format!("{}/{}", tab.root, tab.path),
    };
    plain(&full)
}

/// The whole of the file in view: where the read found it, else the path the tab was opened by. Never a link's text.
pub(crate) fn full_path<'a>(read: Option<&'a FileRead>, tab: Option<&'a CodeTab>) -> &'a str {
    let resolved = read.map(|read| read.resolved_path.as_str()).filter(|path| !path.is_empty());
    resolved.or_else(|| tab.map(|tab| tab.path.as_str())).unwrap_or_default()
}

/// What the path line shows of it: relative to the root that holds it, with the root's name where there are several;
/// outside every root the whole path, `~` for `home`.
pub(crate) fn shown_path(read: Option<&FileRead>, tab: Option<&CodeTab>, home: &str) -> String {
    if let Some(read) = read.filter(|read| !read.root_name.is_empty()) {
        return match (read.root_relative_path.as_str(), read.several_roots) {
            ("" | ".", _) => read.root_name.clone(),
            (below, true) => format!("{}/{below}", read.root_name),
            (below, false) => below.to_owned(),
        };
    }
    at_home(full_path(read, tab), home)
}

/// `full` with `~` for `home`.
pub(crate) fn at_home(full: &str, home: &str) -> String {
    match full.strip_prefix(home).filter(|rest| !home.is_empty() && (rest.is_empty() || rest.starts_with('/'))) {
        Some(rest) => format!("~{rest}"),
        None => full.to_owned(),
    }
}

/// What the answer of the check at the click leads to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AfterCheck<'a> {
    Open(&'a str),
    /// The file may not be handed to the system any more: it is shown in its folder.
    Reveal(&'a str),
    Nothing,
}

pub(crate) fn after_check(read: Option<&FileRead>) -> AfterCheck<'_> {
    match read {
        Some(read) if read.may_open => AfterCheck::Open(&read.resolved_path),
        Some(read) if !read.resolved_path.is_empty() => AfterCheck::Reveal(&read.resolved_path),
        // No permission to reach it: there is no folder to show.
        _ => AfterCheck::Nothing,
    }
}

/// The least room the path is left, in design pixels, before the path line gives something else up.
const PATH_LEAST: f32 = 120.0;

/// What a path line `width` wide gives up, as (the file buttons fold into one menu, the workspace keeps its icon
/// only), and the room that leaves the path. `name` is the width of the workspace's name, `switch` whether the
/// reading|source switch stands there, `buttons` how many file buttons, `changes` the width of the changes bar.
pub(crate) fn fold(width: f32, name: f32, switch: bool, buttons: usize, changes: f32) -> (bool, bool, f32) {
    // A button is 28 wide and 2 apart; the line has 8 at each end and between its three parts; the switch is 66.
    let room = |folded: bool, icon_only: bool| {
        let workspace = if icon_only { 28.0 } else { 36.0 + name };
        let buttons = if folded { 1 } else { buttons };
        width - 32.0 - workspace - if switch { 68.0 } else { 0.0 } - 30.0 * buttons as f32 - changes
    };
    let folded = width > 0.0 && buttons > 1 && room(false, false) < PATH_LEAST;
    let icon_only = width > 0.0 && room(folded, false) < PATH_LEAST;
    (folded, icon_only, room(folded, icon_only))
}

/// `path` in at most `max` characters, cut in its middle so that the file's name is kept; a name that is itself too
/// long is cut in its own middle.
pub(crate) fn cut_path(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_owned();
    }
    let file = name(path);
    match max.checked_sub(file.chars().count() + 2) {
        Some(head) if file.len() < path.len() => format!("{}\u{2026}/{file}", path.chars().take(head).collect::<String>()),
        _ => ui_kit::middle(file, max.max(4)),
    }
}

/// The mark of a file's tab: a document to read, or code.
pub(crate) fn icon(path: &str) -> Lucide {
    let extension = name(path).rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("md" | "markdown" | "txt") => Lucide::FileText,
        _ => Lucide::FileCode,
    }
}

/// What tells one tab from another, stable while the tab lives.
pub fn tab_key(tab: &CodeTab) -> String {
    format!("{}\0{}", tab.root, tab.path)
}

/// Why nothing of a read is shown; `None` for text.
pub(crate) fn body_sentence(body: &FileBody) -> Option<&'static str> {
    match body {
        FileBody::Text { .. } | FileBody::Unchanged => None,
        FileBody::Binary => Some("This file is not text."),
        FileBody::TooLarge => Some("This file is larger than 1 MiB, the most that is shown here."),
        FileBody::Directory => Some("This is a folder."),
        FileBody::NoPermission => Some("There is no permission to read this file."),
    }
}

/// Why a read failed, from the host's code.
pub(crate) fn failure_sentence(code: &str) -> &'static str {
    match code {
        "workspace.file_not_found" => "This file does not exist.",
        "workspace.path_denied" | "workspace.path_outside_root" => "This file may not be read.",
        "workspace.not_found" => "This workspace is gone.",
        "unavailable" => "The host cannot be reached.",
        _ => "This file cannot be read.",
    }
}

/// True for a language that is read as a document, with its source one switch away.
pub(crate) fn is_document(language: &str) -> bool {
    matches!(language, "markdown" | "md")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_named_by_the_last_part_and_told_apart_by_root_and_path() {
        for (path, want) in [("a/b.rs", "b.rs"), ("b.rs", "b.rs"), ("/a/docs/", "docs"), ("/", "/")] {
            assert_eq!(name(path), want);
        }
        let tab = |root: &str| CodeTab { root: root.into(), path: "a".into(), ..CodeTab::default() };
        assert_ne!(tab_key(&tab("x")), tab_key(&tab("y")));
    }

    #[test]
    fn the_path_line_says_where_the_file_is_below_its_root_and_the_whole_of_it_outside() {
        let read = |root: &str, below: &str, several_roots| FileRead {
            body: FileBody::Binary,
            language: String::new(),
            size: 0,
            resolved_path: "/home/u/repo/docs/a.md".into(),
            root_name: root.into(),
            several_roots,
            root_relative_path: below.into(),
            stamp: String::new(),
            may_open: false,
        };
        let shown = |read: &FileRead| shown_path(Some(read), None, "/home/u");
        assert_eq!(shown(&read("app", "docs/a.md", false)), "docs/a.md");
        assert_eq!(shown(&read("app", "docs/a.md", true)), "app/docs/a.md");
        assert_eq!(shown(&read("app", "", true)), "app");
        assert_eq!(shown(&read("", "", false)), "~/repo/docs/a.md");
        // A home that only starts alike is another folder.
        let tab = CodeTab { path: "/home/user2/x".into(), ..CodeTab::default() };
        assert_eq!(shown_path(None, Some(&tab), "/home/u"), "/home/user2/x");
        assert_eq!(full_path(Some(&read("app", "docs/a.md", false)), Some(&tab)), "/home/u/repo/docs/a.md");
    }

    #[test]
    fn a_narrow_path_line_folds_the_buttons_first_then_the_workspace_name() {
        let shape = |width| {
            let (folded, icon_only, _) = fold(width, 40.0, true, 3, 0.0);
            (folded, icon_only)
        };
        assert_eq!(shape(600.0), (false, false));
        assert_eq!(shape(380.0), (true, false));
        assert_eq!(shape(280.0), (true, true));
        // Not laid out yet: nothing is given up.
        assert_eq!(shape(0.0), (false, false));
    }

    #[test]
    fn a_cut_path_keeps_the_files_name() {
        assert_eq!(cut_path("docs/a.md", 20), "docs/a.md");
        assert_eq!(cut_path("very/long/folders/a.md", 12), "very/l\u{2026}/a.md");
        assert!(cut_path("docs/a_very_long_file_name_indeed.rs", 12).ends_with(".rs"));
        assert!(cut_path("docs/a_very_long_file_name_indeed.rs", 12).chars().count() <= 12);
    }

    #[test]
    fn only_a_fresh_answer_saying_open_opens() {
        let mut read = FileRead {
            body: FileBody::Unchanged,
            language: String::new(),
            size: 0,
            resolved_path: "/a".into(),
            root_name: String::new(),
            several_roots: false,
            root_relative_path: String::new(),
            stamp: String::new(),
            may_open: true,
        };
        assert_eq!(after_check(Some(&read)), AfterCheck::Open("/a"));
        read.may_open = false;
        assert_eq!(after_check(Some(&read)), AfterCheck::Reveal("/a"));
        assert_eq!(after_check(None), AfterCheck::Nothing);
    }

    #[test]
    fn every_read_without_text_has_a_sentence() {
        for body in [FileBody::Binary, FileBody::TooLarge, FileBody::Directory, FileBody::NoPermission] {
            assert!(body_sentence(&body).is_some());
        }
        assert!(body_sentence(&FileBody::Unchanged).is_none());
        assert_ne!(failure_sentence("workspace.file_not_found"), failure_sentence("workspace.path_denied"));
    }

    #[test]
    fn a_name_cannot_be_reordered_and_equal_names_are_told_apart() {
        assert_eq!(plain("gpj.\u{202e}exe"), "gpj.exe");
        let tab = |root: &str, path: &str| CodeTab { root: root.into(), path: path.into(), ..CodeTab::default() };
        assert_eq!(detail(&tab("web", "src/a.rs"), None, "/home/u"), "web/src/a.rs");
        assert_eq!(detail(&tab("web", "src/a.rs"), Some("/home/u/web/src/a.rs"), "/home/u"), "~/web/src/a.rs");
        assert_ne!(detail(&tab("web", "src/a.rs"), None, ""), detail(&tab("api", "src/a.rs"), None, ""));
    }

    #[test]
    fn a_file_with_no_place_of_its_own_is_neither_opened_nor_shown() {
        let read = FileRead {
            body: FileBody::NoPermission,
            language: String::new(),
            size: 0,
            resolved_path: String::new(),
            root_name: String::new(),
            several_roots: false,
            root_relative_path: String::new(),
            stamp: String::new(),
            may_open: false,
        };
        assert_eq!(after_check(Some(&read)), AfterCheck::Nothing);
    }
}
