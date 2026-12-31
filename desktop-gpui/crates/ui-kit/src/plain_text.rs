//! Text drawn exactly as it is written that takes part in the window's text selection (FUG-610): a user's message, a
//! thought, a command's output, a diff. A drag must run from it into a reply, and the Kit orders the text of one drag by
//! the order its `TextView`s were painted in; `SelectableText` sorts by a number of its own and would not fit between
//! them. So the text is drawn as the one code block of a `TextView`, stripped of the block's look. The font, size, line
//! height, colour and white space are those of the element it is placed in.

use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use gpui::prelude::*;
use gpui::{transparent_black, App, ElementId, HighlightStyle, MouseButton, MouseMoveEvent, SharedString, StyleRefinement, Window};
use gpui_base::input::Copy;
use gpui_base::text::{CodeBlock, TextView, TextViewStyle};
use gpui_base::TextSelection;

use crate::clipboard::copy_text;

type Highlights = Vec<(Range<usize>, HighlightStyle)>;
type Highlighter = dyn Fn(&CodeBlock) -> Highlights + Send + Sync;

/// What is kept between frames: the text's Markdown form is made only when the text changes, so the `TextView` is
/// handed the same string and parses it once. The highlighter reads the colours from here and stays the same one while
/// the text grows: handing the view another one drops the selection.
#[derive(Default)]
struct Cache {
    text: SharedString,
    markdown: SharedString,
    colors: Arc<Mutex<Colors>>,
    highlighter: Option<Arc<Highlighter>>,
}

/// Highlights and the text whose bytes their ranges count.
#[derive(Default)]
struct Colors {
    text: SharedString,
    highlights: Highlights,
}

impl Cache {
    fn update(&mut self, text: SharedString, highlights: Highlights) {
        let changed = self.markdown.is_empty() || self.text != text;
        if changed {
            self.markdown = fenced(&text).into();
            self.text = text.clone();
        }
        let mut colors = self.colors.lock().unwrap_or_else(PoisonError::into_inner);
        // The view keeps the colours it worked out for a block until the block or the highlighter changes. A new text is
        // a new block; new colours for the same text (another theme) need a new highlighter.
        let recolored = !changed && colors.highlights != highlights;
        *colors = Colors { text, highlights };
        drop(colors);
        // One with no colours too: without it the block is painted as code, by what the text looks like (FUG-716).
        if recolored || self.highlighter.is_none() {
            self.highlighter = Some(highlighter(self.colors.clone()));
        }
    }
}

#[derive(IntoElement)]
pub struct PlainText {
    id: ElementId,
    text: SharedString,
    highlights: Highlights,
}

/// Selectable text shown as written. `id` names it among its siblings.
pub fn plain_text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> PlainText {
    PlainText { id: id.into(), text: text.into(), highlights: Vec::new() }
}

impl PlainText {
    /// Colours and weights over byte ranges of the text, in order and without overlap.
    pub fn highlights(mut self, highlights: Highlights) -> Self {
        self.highlights = highlights;
        self
    }

    /// The colours it was handed, for the tests of a caller.
    pub fn highlighted(&self) -> &[(Range<usize>, HighlightStyle)] {
        &self.highlights
    }
}

/// The Markdown of one fenced block holding `text`: the fence is longer than any run of backticks inside. The block is
/// left open, so a text that grows is still a longer version of what the view holds, and its selection stays.
fn fenced(text: &str) -> String {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{text}")
}

fn highlighter(colors: Arc<Mutex<Colors>>) -> Arc<Highlighter> {
    Arc::new(move |block| {
        let colors = colors.lock().unwrap_or_else(PoisonError::into_inner);
        let code = block.code();
        // The ranges index the text; a parser that changed a byte (a NUL, say) gets plain text, not shifted colours. It
        // drops the last line end, both bytes of a CRLF one.
        let ends = |text: &str| text.trim_end_matches(['\n', '\r']).len();
        if code.get(..ends(&code)) != colors.text.get(..ends(&colors.text)) {
            return Vec::new();
        }
        let clipped = colors.highlights.iter().map(|(range, style)| (range.start..range.end.min(code.len()), *style));
        let fits = |r: &Range<usize>| r.start < r.end && code.is_char_boundary(r.start) && code.is_char_boundary(r.end);
        clipped.filter(|(range, _)| fits(range)).collect()
    })
}

/// The style of a Kit block with no border and no background of its own, for text that stands in a frame of ours.
pub fn frameless() -> StyleRefinement {
    StyleRefinement::default().border_0().bg(transparent_black())
}

impl RenderOnce for PlainText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let rem = window.rem_size();
        let size = style.font_size.to_pixels(rem);
        let line = style.line_height_in_pixels(rem);
        #[cfg(any(test, feature = "test-support"))]
        crate::test_hooks::note_drawn(&self.id, &self.highlights);
        let block = frameless().p_0().font_family(style.font_family.clone()).text_size(size).line_height(line);
        let view_style = TextViewStyle::from_theme(&gpui_base::Theme::global(cx)).with_foreground(style.color).with_code_block(block);

        let cache = window.use_keyed_state(self.id.clone(), cx, |_, _| Cache::default());
        let (markdown, highlighter) = cache.update(cx, |cache, _| {
            cache.update(self.text, self.highlights);
            (cache.markdown.clone(), cache.highlighter.clone())
        });
        let view = TextView::markdown(self.id, markdown).style(view_style);
        match highlighter {
            Some(highlighter) => view.shared_code_block_highlighter(highlighter),
            None => view,
        }
    }
}

/// Ctrl/Cmd+C over `element` copies the window's selection as it was selected. The Kit's own handlers trim it, which
/// drops the indent of a first line of code; with nothing selected the keys go on to them.
pub fn copy_exactly<E: InteractiveElement>(element: E) -> E {
    element.capture_action(|_: &Copy, window, cx| {
        // A drag past the end of a line also picks up the line breaks after it, which nobody selected.
        let text = TextSelection::selected_text(window, cx);
        let text = text.trim_matches(['\n', '\r']);
        if !text.trim().is_empty() {
            copy_text(text, cx);
            cx.stop_propagation();
        }
    })
}

/// Calls `on_select` while a drag over `element` selects text, and when the button comes up with text selected (a double
/// or triple click selects without a drag).
pub fn while_selecting<E: InteractiveElement>(element: E, on_select: impl Fn(&mut App) + Clone + 'static) -> E {
    let on_up = on_select.clone();
    element
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            if event.pressed_button == Some(MouseButton::Left) && TextSelection::has_selection(window, cx) {
                on_select(cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            if TextSelection::has_selection(window, cx) {
                on_up(cx);
            }
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use gpui::{div, prelude::*, Context, HighlightStyle, TestAppContext, Window};
    use gpui_base::text::{CodeBlock, TextView, TextViewDefaults};

    use super::{fenced, highlighter, plain_text, Colors, Highlights};

    struct Message;

    impl gpui::Render for Message {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(plain_text("m", "git status"))
        }
    }

    #[gpui::test]
    fn text_shown_as_written_is_never_given_to_the_painter_of_code(cx: &mut TestAppContext) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::apply(gpui_component::ThemeMode::Dark, cx);
            TextViewDefaults::new()
                .with_code_block_highlighter(move |_: &CodeBlock| {
                    count.fetch_add(1, Ordering::Relaxed);
                    Vec::new()
                })
                .install(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| Message);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(asked.load(Ordering::Relaxed), 0);
    }

    struct Code(Arc<Mutex<Vec<Highlights>>>);

    impl gpui::Render for Code {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text = "a\r\nbb\r\n";
            let highlights = [0..1, 3..5, 5..7].map(|range| (range, HighlightStyle::default())).to_vec();
            let paint = highlighter(Arc::new(Mutex::new(Colors { text: text.into(), highlights })));
            let seen = self.0.clone();
            let view = TextView::markdown("code", fenced(text));
            div().child(view.shared_code_block_highlighter(Arc::new(move |block: &CodeBlock| {
                seen.lock().unwrap().push(paint(block));
                Vec::new()
            })))
        }
    }

    /// The parser drops the last line end of a CRLF text, both bytes: the colours must stay.
    #[gpui::test]
    fn a_crlf_text_keeps_its_colours(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::apply(gpui_component::ThemeMode::Dark, cx);
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let held = seen.clone();
        let (_, cx) = cx.add_window_view(|_, _| Code(held));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let seen = seen.lock().unwrap();
        let ranges: Vec<_> = seen.first().into_iter().flatten().map(|(range, _)| range.clone()).collect();
        assert_eq!(ranges, [0..1, 3..5]);
    }

    #[test]
    fn the_fence_is_longer_than_any_backtick_run_in_the_text() {
        assert_eq!(fenced("a\nb"), "```\na\nb");
        assert_eq!(fenced("```\nx\n````"), "`````\n```\nx\n````");
    }
}
