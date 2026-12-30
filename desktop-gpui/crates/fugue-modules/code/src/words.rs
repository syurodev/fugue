//! What the slot says, worked out from values alone.

use fugue_store::{CodeTab, FileBody, FileRead};
use gpui_kit_assets::IconName as Lucide;

/// The name of a path: its last part, the whole when it has none.
pub(crate) fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(path)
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

/// The mark of a file's tab: a document to read, or code.
pub(crate) fn icon(path: &str) -> Lucide {
    let extension = name(path).rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("md" | "markdown" | "txt") => Lucide::FileText,
        _ => Lucide::FileCode,
    }
}

/// What tells one tab from another, stable while the tab lives.
pub(crate) fn key(tab: &CodeTab) -> String {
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
        assert_ne!(key(&tab("x")), key(&tab("y")));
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
    fn every_read_without_text_has_a_sentence() {
        for body in [FileBody::Binary, FileBody::TooLarge, FileBody::Directory, FileBody::NoPermission] {
            assert!(body_sentence(&body).is_some());
        }
        assert!(body_sentence(&FileBody::Unchanged).is_none());
        assert_ne!(failure_sentence("workspace.file_not_found"), failure_sentence("workspace.path_denied"));
    }
}
