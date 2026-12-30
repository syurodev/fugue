//! A file's text as code (FUG-496): the Kit's editor, read-only, with line numbers and no wrapping. Only the lines in
//! view are laid out, and selecting and copying work as in any editor. Editing small things comes later, in this view.

use gpui::prelude::*;
use gpui::{point, App, Context, Entity, IntoElement, Pixels, SharedString, Subscription, Window};
use gpui_component::input::{Editor, EditorState};
use gpui_component::ActiveTheme as _;

/// The editor's row, in times its font size (the Kit's own, not exported).
const LINE_HEIGHT: f32 = 1.5;

/// The languages the build highlights; another is drawn plain.
fn highlighted(language: &str) -> &'static str {
    match language {
        "bash" | "sh" | "shell" => "bash",
        "go" => "go",
        "python" => "python",
        "rust" => "rust",
        "typescript" | "javascript" | "tsx" | "jsx" => "typescript",
        "json" => "json",
        _ => "text",
    }
}

/// The text of one file and where the person is in it.
pub struct CodeText {
    state: Entity<EditorState>,
}

impl CodeText {
    /// `text` is drawn in the colours of `language`; `first_line` is the line in view, 0-based.
    pub fn new<V: 'static>(language: &str, text: &str, first_line: u32, window: &mut Window, cx: &mut Context<V>) -> Self {
        let language = highlighted(language);
        let state = cx.new(|cx| EditorState::new(window, cx).language(language).soft_wrap(false).searchable(true));
        let this = Self { state };
        this.set(text, first_line, window, cx);
        this
    }

    /// Puts a new text in, with `first_line` at the top of the view.
    pub fn set(&self, text: &str, first_line: u32, window: &mut Window, cx: &mut App) {
        let text = SharedString::from(text.to_owned());
        let line: Pixels = cx.theme().mono_font_size * LINE_HEIGHT;
        self.state.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            if first_line > 0 {
                let top = -(line * first_line as f32);
                state.set_scroll_offset(point(gpui::px(0.0), top), cx);
            }
        });
    }

    /// The line at the top of the view, 0-based; `None` before the first layout.
    pub fn first_line(&self, cx: &App) -> Option<u32> {
        let state = self.state.read(cx);
        let line = f32::from(state.line_height()?);
        let top = -f32::from(state.scroll_offset().y);
        Some((top / line.max(1.0)).round().max(0.0) as u32)
    }

    /// Calls `moved` whenever the editor changes, a scroll among the changes.
    pub fn on_change<V: 'static>(&self, cx: &mut Context<V>, moved: impl Fn(&mut V, &mut Context<V>) + 'static) -> Subscription {
        cx.observe(&self.state, move |view, _, cx| moved(view, cx))
    }

    /// Fills its parent. `name` is what a screen reader says.
    pub fn view(&self, name: impl Into<SharedString>) -> impl IntoElement {
        Editor::new(&self.state).readonly(true).appearance(false).bordered(false).h(gpui::relative(1.0)).aria_label(name.into())
    }
}
