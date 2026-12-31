//! Assistant text and fenced code: the Kit `TextView` parses the Markdown on a background task, caches
//! the parse in element state keyed by item id, and highlights fences with tree-sitter.

use gpui::prelude::*;
use gpui::{div, App, ElementId, IntoElement, SharedString};

use fugue_docview::CodeCopy;
use ui_kit::px;
use ui_kit::Tokens;

/// `whole` says that the text will not grow: these rows get no spec to say it.
pub fn render(id: impl Into<ElementId>, source: &SharedString, copy: CodeCopy, whole: bool, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let text = fugue_docview::markdown(id, source.clone(), None, copy).whole(whole);
    div().w_full().min_w_0().text_size(px(13.0)).line_height(px(20.0)).text_color(t.fg).child(text)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use gpui::{Context, TestAppContext, Window};

    use super::*;

    struct Row;

    impl gpui::Render for Row {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let copy = CodeCopy {
                copied: Arc::new(|_, _| false),
                copy: Arc::new(|_, _, _| {}),
                group: "g".into(),
                hold: Arc::new(|_| {}),
                owner: "m".into(),
                copied_label: "".into(),
            };
            super::render("row", &"```\ngit status".into(), copy, true, cx)
        }
    }

    #[gpui::test]
    fn a_whole_row_that_ends_inside_a_fence_is_coloured(cx: &mut TestAppContext) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
            ui_kit::set_code_painter(
                move |_| {
                    count.fetch_add(1, Ordering::Relaxed);
                    Vec::new()
                },
                cx,
            );
        });
        let (_, cx) = cx.add_window_view(|_, _| Row);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(asked.load(Ordering::Relaxed) > 0);
    }
}
