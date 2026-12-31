//! The file a Read, Edit or Write row names, as a link in its line (FUG-496). The path is the host's, from the call.

use fugue_docview::{menu_on_key, FileTarget, OpenFile};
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
    let (asked, menu) = (target.clone(), open.clone());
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
    let link = div().id(id).debug_selector(|| "file-link".into()).role(Role::Button).aria_label(label).max_w_full().min_w_0().flex().px_1();
    menu_on_key(pressable(link, press, cx), asked, false, menu)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .children(shown.into_iter().flatten())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use gpui::{point, Context, Modifiers, Render, TestAppContext, Window};

    use super::*;

    /// A row that folds when pressed, with a file's link in it.
    struct Row {
        folds: Rc<Cell<u32>>,
        opened: Arc<Mutex<Vec<String>>>,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (folds, opened) = (self.folds.clone(), self.opened.clone());
            let open: OpenFile = Arc::new(move |file, _| opened.lock().unwrap().push(file.path));
            let file = target(&spec("read", "src/a.rs", "")).unwrap();
            let row = div().id("row").size_full().on_click(move |_, _, _| folds.set(folds.get() + 1));
            row.child(link("t1", "src/a.rs".into(), file, open, cx))
        }
    }

    #[gpui::test]
    fn a_press_on_the_link_opens_the_file_and_leaves_the_row(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
        });
        let (folds, opened): (Rc<Cell<u32>>, Arc<Mutex<Vec<String>>>) = Default::default();
        let row = Row { folds: folds.clone(), opened: opened.clone() };
        let (_, cx) = cx.add_window_view(|_, _| row);
        cx.run_until_parked();
        let link = cx.debug_bounds("file-link").unwrap();
        cx.simulate_click(link.center(), Modifiers::default());
        assert_eq!((opened.lock().unwrap().as_slice(), folds.get()), (["src/a.rs".to_owned()].as_slice(), 0));
        // Beside the link the press is the row's.
        cx.simulate_click(point(link.center().x, link.bottom() + link.size.height), Modifiers::default());
        assert_eq!((opened.lock().unwrap().len(), folds.get()), (1, 1));
    }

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
