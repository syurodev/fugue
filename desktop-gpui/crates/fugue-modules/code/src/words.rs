//! What the slot says, worked out from values alone.

use fugue_store::{CodeTab, FileBody};
use gpui_kit_assets::IconName as Lucide;

/// The name of a path: its last part, the whole when it has none.
pub(crate) fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(path)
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
    fn every_read_without_text_has_a_sentence() {
        for body in [FileBody::Binary, FileBody::TooLarge, FileBody::Directory, FileBody::NoPermission] {
            assert!(body_sentence(&body).is_some());
        }
        assert!(body_sentence(&FileBody::Unchanged).is_none());
        assert_ne!(failure_sentence("workspace.file_not_found"), failure_sentence("workspace.path_denied"));
    }
}
