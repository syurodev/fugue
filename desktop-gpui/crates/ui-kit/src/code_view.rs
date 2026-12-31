//! A file's text as code (FUG-496): the Kit's editor, read-only, with line numbers and no wrapping. Only the lines in
//! view are laid out, and selecting and copying work as in any editor. Editing small things comes later, in this view.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, point, App, Context, Entity, FocusHandle, Focusable as _, IntoElement, Pixels, SharedString, Subscription, Window};
use gpui_component::input::{Editor, EditorState, LineDecorationCollection};
use gpui_component::ActiveTheme as _;

use crate::code_bounds::Plain;
use crate::code_file::{highlighters, Colours};
use crate::code_jump::{Glide, Jump, Mark, Rest};
use crate::code_layer::Marked;
use crate::grammars::register_grammars;
use crate::languages::grammar_of_tag;
use crate::{px, Tokens, TEXT_SM};

/// The editor's row, in times its font size (the Kit's own, not exported).
const LINE_HEIGHT: f32 = 1.5;
const PLAIN_H: f32 = 28.0;

/// The row height before the editor has been laid out, rounded to whole pixels as GPUI rounds a line height.
fn guessed_row(cx: &App) -> Pixels {
    gpui::px((cx.theme().mono_font_size.as_f32() * LINE_HEIGHT).round())
}

/// The line asked for, until the editor has drawn and said how tall its rows are.
#[derive(Clone, Copy)]
pub(crate) struct Placing {
    pub(crate) line: u32,
    /// Its content row, which counts the blank rows above it.
    pub(crate) at: u32,
    /// The row height the view was put there with.
    pub(crate) row: Pixels,
}

/// The text of one file and where the person is in it.
pub struct CodeText {
    pub(crate) state: Entity<EditorState>,
    /// The changed-line marks of the text (`code_layer`).
    pub(crate) marked: Marked,
    pub(crate) tints: Option<LineDecorationCollection>,
    /// What was read of the file, for its colours and why it has none.
    pub(crate) colours: Rc<Colours>,
    pub(crate) placing: Rc<Cell<Option<Placing>>>,
    band: Option<LineDecorationCollection>,
    strength: Rc<Cell<f32>>,
    /// The number of the newest jump; an older one stops.
    newest: Rc<Cell<u64>>,
    /// How far `set_marks` has moved the view to keep what is looked at, in all.
    pub(crate) shifted: Rc<Cell<f32>>,
    /// Where it left the view.
    pub(crate) rest: Rc<Cell<Rest>>,
    /// The buffer line the newest jump is bound for, and its row.
    pub(crate) goal: Rc<Cell<(u32, u32)>>,
}

impl CodeText {
    /// `text` is drawn in the colours of `language`; `first_line` is the line in view, 0-based.
    pub fn new<V: 'static>(language: &str, text: &str, first_line: u32, window: &mut Window, cx: &mut Context<V>) -> Self {
        register_grammars();
        let grammar = grammar_of_tag(language).unwrap_or("text");
        let state = cx.new(|cx| EditorState::new(window, cx).language(grammar).soft_wrap(false).searchable(true));
        // The Kit's own highlighter parses on the UI thread, and is not to see any text: this one goes in before one.
        let colours = Rc::<Colours>::default();
        state.update(cx, |state, cx| state.set_highlighter_factory(highlighters(colours.clone()), cx));
        let this = Self {
            state,
            marked: Marked::default(),
            tints: None,
            colours,
            placing: Rc::default(),
            band: None,
            strength: Rc::new(Cell::new(1.0)),
            newest: Rc::default(),
            shifted: Rc::default(),
            rest: Rc::default(),
            goal: Rc::default(),
        };
        this.set(text, first_line, window, cx);
        this
    }

    /// Puts a new text in, with `first_line` at the top of the view and the sideways place kept.
    pub fn set(&self, text: &str, first_line: u32, window: &mut Window, cx: &mut App) {
        let text = SharedString::from(text.to_owned());
        let x = self.state.read(cx).scroll_offset().x;
        self.state.update(cx, |state, cx| state.set_value(text, window, cx));
        let row = self.state.read(cx).line_height().unwrap_or_else(|| guessed_row(cx));
        let at = self.row_of_line(first_line);
        let top = point(x, -(row * at as f32));
        self.state.update(cx, |state, cx| state.set_scroll_offset(top, cx));
        self.placing.set(Some(Placing { line: first_line, at, row }));
        settle(self.state.downgrade(), self.placing.clone(), window);
    }

    /// The line at the top of the view, 0-based.
    pub fn first_line(&self, cx: &App) -> Option<u32> {
        let state = self.state.read(cx);
        match (self.placing.get(), state.line_height()) {
            // Not yet put there with the editor's own rows: what was asked for is where it is going.
            (Some(placing), row) if row.is_none_or(|row| row != placing.row) => Some(placing.line),
            (_, row) => {
                let top = -f32::from(state.scroll_offset().y);
                Some(self.line_of_row((top / f32::from(row?).max(1.0)).round().max(0.0) as u32))
            }
        }
    }

    /// Calls `moved` whenever the editor changes, a scroll among the changes.
    pub fn on_change<V: 'static>(&self, cx: &mut Context<V>, moved: impl Fn(&mut V, &mut Context<V>) + 'static) -> Subscription {
        cx.observe(&self.state, move |view, _, cx| moved(view, cx))
    }

    /// Takes the view to `first_line` (0-based) and bands the lines `first..=last` (1-based) for a moment; at once
    /// under reduced motion. The number of the jump comes back, for `stayed`.
    pub fn go_to(&mut self, first_line: u32, (first, last): (u32, u32), window: &mut Window, cx: &mut App) -> u64 {
        let number = self.newest.get().wrapping_add(1);
        self.newest.set(number);
        // An editor not yet laid out keeps its wanted line, so that it lands there with its own rows.
        if self.state.read(cx).line_height().is_some() {
            self.placing.set(None);
        }
        let rows = first.saturating_sub(1) as usize..last.max(first) as usize;
        let band = Rc::new(Mark { rows, strength: self.strength.clone() });
        let band = match &self.band {
            Some(held) => {
                held.set_provider(band, cx);
                held.clone()
            }
            None => self.state.update(cx, |state, cx| state.create_line_decorations_collection(band, cx)),
        };
        self.band = Some(band.clone());
        let row = self.state.read(cx).line_height().unwrap_or_else(|| guessed_row(cx));
        self.goal.set((first_line, self.row_of_line(first_line)));
        self.rest.set(Rest::Gliding);
        let jump =
            Jump { newest: self.newest.clone(), number, shifted: self.shifted.clone(), rest: self.rest.clone(), goal: self.goal.clone() };
        let glide = Glide::new(self.state.downgrade(), row, band, self.strength.clone(), jump);
        glide.start(window, cx);
        number
    }

    /// Whether the view still stands where jump `number` took it, or is on its way: no jump since, and
    /// nothing has scrolled it.
    pub fn stayed(&self, number: u64, cx: &App) -> bool {
        number == self.newest.get()
            && match self.rest.get() {
                Rest::Moved => false,
                Rest::Gliding => true,
                Rest::At(at) => (self.state.read(cx).scroll_offset().y - at).abs() <= gpui::px(1.0),
            }
    }

    pub fn select_all(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.select_all(window, cx));
    }

    /// What takes the keys when the code is to have them.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.read(cx).focus_handle(cx)
    }

    /// Fills its parent. `name` is what a screen reader says. A file left plain says why under its text.
    pub fn view(&self, name: impl Into<SharedString>) -> impl IntoElement {
        let editor =
            Editor::new(&self.state).readonly(true).appearance(false).bordered(false).h(gpui::relative(1.0)).aria_label(name.into());
        let why = self.colours.why().map(PlainLine);
        div().flex().flex_col().size_full().child(div().flex_1().min_h_0().child(editor)).children(why)
    }
}

/// The quiet line under a file that has no colours, in the style of the Code slot's other lines.
#[derive(IntoElement)]
struct PlainLine(Plain);

impl RenderOnce for PlainLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::of(cx);
        let line = div().debug_selector(|| "code-plain".into()).flex_none().flex().items_center().h(px(PLAIN_H)).px_2();
        let line = line.border_t_1().border_color(t.border_subtle).text_size(px(TEXT_SM)).text_color(t.fg_muted);
        line.child(div().truncate().child(self.0.said()))
    }
}

/// Puts the view on its line again once the editor knows how tall its rows are, which it does after its first layout.
fn settle(state: gpui::WeakEntity<EditorState>, placing: Rc<Cell<Option<Placing>>>, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let (Some(wanted), Some(state)) = (placing.get(), state.upgrade()) else { return };
        let Some(row) = state.read(cx).line_height() else { return settle(state.downgrade(), placing, window) };
        if row != wanted.row {
            state.update(cx, |state, cx| {
                let x = state.scroll_offset().x;
                state.set_scroll_offset(point(x, -(row * wanted.at as f32)), cx);
            });
        }
        placing.set(None);
    });
}

#[cfg(test)]
#[path = "code_view_tests.rs"]
mod tests;
