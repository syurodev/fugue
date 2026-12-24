//! How the composer's box unfolds (FUG-606). Empty, the field stands between "+" and the send button in one row. With
//! text it takes the whole width on a row of its own above them. The bottom edge stays and the top edge rises: the text
//! fades in as it goes up while the placeholder fades where it was, and back again. One `Tween` owns the progress, so a
//! keystroke half way turns it round from where it is. The field stays one element in one place throughout: only the
//! space around it changes. What is faded out is a picture, never the field's value.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, Context, Div, Pixels, SharedString, Window};
use gpui_component::h_flex;

use ui_kit::{px, wrapped_lines, Tokens, Tween, COMPOSER_BUTTON, TEXT_BODY};

use crate::composer::{Composer, PLACEHOLDER};
use crate::composer_row::{expand_shown, BUTTON_GAP};

/// The inset the Kit's textarea gives its text at the composer's size, to each side and above.
const TEXT_INSET: f32 = 10.0;
const TEXT_TOP: f32 = 8.0;
/// How much of a departed text is drawn while it fades: more than the field ever shows.
const GHOST_CHARS: usize = 600;

/// What the unfolding keeps between frames. It starts over with the target, so another session's box is as it is at once.
pub(crate) struct Unfold {
    progress: Tween,
    /// The field's height as last drawn with its own row.
    field_h: Rc<Cell<Pixels>>,
    /// The text the field last held, drawn while it fades out.
    ghost: SharedString,
}

impl Default for Unfold {
    fn default() -> Self {
        Self { progress: Tween::out(200), field_h: Rc::default(), ghost: SharedString::default() }
    }
}

/// Whether the field has its own row. Any text counts, white space too: the caret never stands on the placeholder's row
/// with something in the field. An expanded field has its own row whatever it holds.
fn unfolded(value: &str, expanded: bool) -> bool {
    !value.is_empty() || expanded
}

/// The room above and below the field at progress `u`, in the units of `row`, the height of one row. With its own row the
/// field is as high as it is and the buttons' row opens under it; without, it shares that row and the box above it
/// closes from `field`, the height it last had on its own.
fn room(own_row: bool, u: f32, field: f32, row: f32) -> (f32, f32) {
    if own_row {
        (0.0, row * u)
    } else {
        (field.max(row) * u, 0.0)
    }
}

fn ghost_of(value: &str) -> SharedString {
    value.chars().take(GHOST_CHARS).collect::<String>().into()
}

impl Composer {
    /// "+", `field` and the buttons as one row, or the field above them. Returns the box's content and how far the
    /// unfolding is.
    pub(crate) fn box_content(&mut self, field: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> (Div, f32) {
        let value = self.input.read(cx).value().to_string();
        let expanded = self.keys.expanded;
        let own_row = unfolded(&value, expanded);
        let u = self.motion.unfold.progress.value(if own_row { 1.0 } else { 0.0 }, window, cx);
        if !value.is_empty() {
            self.motion.unfold.ghost = ghost_of(&value);
        } else if u <= 0.0 {
            self.motion.unfold.ghost = SharedString::default();
        }
        // The text wraps at the width it has on its own row, whichever way the box is going.
        let width = self.keys.field_w.get() / px(1.0) - 2.0 * TEXT_INSET;
        let lines = if width > 0.0 { wrapped_lines(&value, TEXT_BODY, width, window, cx) } else { 0 };
        let expand = expand_shown(lines, expanded).then(|| self.expand_button(cx));
        let (send, send_w) = self.send_buttons(&value, window, cx);
        let plus = self.plus_button(cx);

        let row = COMPOSER_BUTTON;
        let measured = self.motion.unfold.field_h.get();
        let (above, below) = room(own_row, u, measured / px(1.0), row);
        let (seen, id) = (self.motion.unfold.field_h.clone(), cx.entity_id());
        let height = canvas(
            move |drawn, window, cx| {
                if own_row && seen.replace(drawn.size.height) != drawn.size.height {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let field = div()
            .relative()
            .min_w_0()
            .when(!own_row, |el| el.ml(px(row + BUTTON_GAP)).mr(px(send_w + BUTTON_GAP)))
            .opacity(if own_row { u } else { 1.0 - u })
            .child(field)
            .child(height);

        let (width, id) = (self.keys.field_w.clone(), cx.entity_id());
        let span = canvas(
            move |drawn, window, cx| {
                if width.replace(drawn.size.width) != drawn.size.width {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let buttons = h_flex()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .gap(px(BUTTON_GAP))
            .child(plus)
            .child(div().flex_1())
            .children(expand)
            .child(send);
        let content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .child(div().h(px(above)))
            .child(field)
            .child(div().h(px(below)))
            .children(self.ghosts(&value, own_row, u, cx))
            .child(buttons)
            .child(span);
        (content, u)
    }

    /// What is on its way out, as a picture over the box: the placeholder where it stood, or the text that was there.
    fn ghosts(&self, value: &str, own_row: bool, u: f32, cx: &Context<Self>) -> Option<Div> {
        let t = Tokens::of(cx);
        let layer = div().absolute().top_0().left_0().size_full().overflow_hidden().text_size(px(TEXT_BODY));
        if own_row && u < 1.0 && !value.is_empty() {
            let text = div()
                .absolute()
                .bottom_0()
                .left(px(COMPOSER_BUTTON + BUTTON_GAP + TEXT_INSET))
                .right(px(COMPOSER_BUTTON + BUTTON_GAP + TEXT_INSET))
                .h(px(COMPOSER_BUTTON))
                .flex()
                .items_center()
                .text_color(t.fg_muted)
                .opacity(1.0 - u)
                .child(div().min_w_0().truncate().child(PLACEHOLDER));
            Some(layer.child(text))
        } else if !own_row && u > 0.0 {
            let text = div()
                .absolute()
                .top(px(TEXT_TOP))
                .left(px(TEXT_INSET))
                .right(px(TEXT_INSET))
                .text_color(t.fg)
                .opacity(u)
                .child(self.motion.unfold.ghost.clone());
            Some(layer.child(text))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_text_unfolds_the_box_and_so_does_expanding() {
        assert!(!unfolded("", false));
        assert!(unfolded(" ", false));
        assert!(unfolded("\n", false));
        assert!(unfolded("a", false));
        assert!(unfolded("", true));
    }

    #[test]
    fn one_line_has_the_same_height_whichever_way_the_box_is_going() {
        for u in [0.0, 0.25, 0.5, 1.0] {
            let height = |own_row| {
                let (above, below) = room(own_row, u, 32.0, 32.0);
                // The field itself is one row high either way.
                above + 32.0 + below
            };
            assert_eq!(height(true), height(false), "{u}");
        }
    }

    #[test]
    fn a_long_text_closes_from_its_own_height() {
        assert_eq!(room(false, 1.0, 96.0, 32.0), (96.0, 0.0));
        assert_eq!(room(false, 0.0, 96.0, 32.0), (0.0, 0.0));
    }

    #[test]
    fn the_ghost_is_cut_to_what_could_be_seen() {
        assert_eq!(ghost_of(&"é".repeat(GHOST_CHARS + 5)).chars().count(), GHOST_CHARS);
    }
}
