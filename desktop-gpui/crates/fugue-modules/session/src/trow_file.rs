//! The file a Read, Edit or Write row names, as a link in its line (FUG-496). The path is the host's, from the call.

use fugue_docview::{FileTarget, OpenFile};
use fugue_store::TranscriptRowSpec;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, Role, SharedString};
use gpui_component::tooltip::Tooltip;
use ui_kit::pressable;

/// The file of a row that reads or writes one that is still there.
pub(crate) fn target(spec: &TranscriptRowSpec) -> Option<FileTarget> {
    if !matches!(spec.verb.as_str(), "read" | "edited" | "created") || spec.path.is_empty() {
        return None;
    }
    // `12` or `12-20`, as the host words the lines a read asked for.
    let (first, last) = spec.lines.split_once('-').unwrap_or((&spec.lines, ""));
    Some(FileTarget::new(&spec.path, first.parse().unwrap_or(0), last.parse().unwrap_or(0)))
}

/// The folders of a path and its file name with the `/` before it: a narrow line cuts the first and keeps the second.
fn parts(words: &str) -> (&str, &str) {
    words.split_at(words.rfind('/').unwrap_or(0))
}

/// `words` as a link to the row's file. It keeps its own click from the row, which folds the call's detail.
pub(crate) fn link(item_id: &str, words: SharedString, target: FileTarget, open: OpenFile, cx: &App) -> AnyElement {
    let id = ElementId::from(SharedString::from(format!("file:{item_id}")));
    let tip = SharedString::from(target.label());
    let label = SharedString::from(format!("Open {}", target.path));
    let press = move |cx: &mut App| {
        cx.stop_propagation();
        open(target.clone(), cx);
    };
    let (folders, name) = parts(&words);
    let cut = || div().overflow_hidden().whitespace_nowrap().text_ellipsis();
    let shown = [
        (!folders.is_empty()).then(|| cut().min_w_0().child(SharedString::from(folders.to_owned()))),
        Some(cut().flex_shrink_0().max_w_full().child(SharedString::from(name.to_owned()))),
    ];
    let link = div().id(id).role(Role::Button).aria_label(label).max_w_full().min_w_0().flex().px_1();
    pressable(link, press, cx)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .children(shown.into_iter().flatten())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(verb: &str, path: &str, lines: &str) -> TranscriptRowSpec {
        TranscriptRowSpec { verb: verb.into(), path: path.into(), lines: lines.into(), ..Default::default() }
    }

    #[test]
    fn only_a_call_on_a_file_that_is_there_links_to_it() {
        let read = target(&spec("read", "/a.rs", "12-20")).map(|t| (t.path.clone(), t.line, t.line_end));
        assert_eq!(read, Some(("/a.rs".into(), Some(12), Some(20))));
        assert_eq!(target(&spec("edited", "/a.rs", "")).and_then(|t| t.line), None);
        assert!(target(&spec("deleted", "/a.rs", "")).is_none() && target(&spec("listed", "/a", "")).is_none());
        assert!(target(&spec("read", "", "")).is_none());
    }

    #[test]
    fn a_narrow_line_cuts_the_folders_and_keeps_the_name() {
        assert_eq!(parts("src/deep/a.rs"), ("src/deep", "/a.rs"));
        assert_eq!(parts("a.rs"), ("", "a.rs"));
        assert_eq!(parts("/a.rs"), ("", "/a.rs"));
    }
}
