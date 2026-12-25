//! How the composer's box unfolds (FUG-606). Empty, the field stands between "+" and the send button in one row. With
//! text it takes the whole width on a row of its own above them. The bottom edge stays and the top edge rises: the text
//! fades in as it goes up while the placeholder fades where it was, and back again. One `Tween` owns the progress, so a
//! keystroke half way turns it round from where it is. The box's height runs from the height last drawn to the one it is
//! going to, so neither a turn-round nor a change of line count makes it jump. The field stays one element in one place
//! throughout: only the space around it changes. What is faded out is a picture, never the field's value.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, Bounds, Context, Div, Pixels, SharedString, Window};
use gpui_component::h_flex;

use ui_kit::{px, wrapped_lines, Follow, Tokens, Tween, COMPOSER_BUTTON, TEXT_BODY};

use crate::composer::{Composer, MAX_ROWS, PLACEHOLDER};
use crate::composer_row::{expand_shown, BUTTON_GAP};
use crate::composer_status::NARROW_W;

/// The inset the Kit's textarea gives its text at the composer's size, to each side.
const TEXT_INSET: f32 = 10.0;
/// The width the Kit's textarea keeps free right of a wrapped line.
const TEXT_RIGHT_MARGIN: f32 = 10.0;
/// The longest text drawn while it fades out, far beyond what the expanded field shows. A longer one goes at once.
const GHOST_CHARS: usize = 20_000;
/// The placeholders of a narrow box, longest first.
const SHORT_PLACEHOLDERS: [&str; 2] = ["Message Fugue", "Message"];

/// What the unfolding keeps between frames. It starts over with the target, so another session's box is as it is at once.
pub(crate) struct Unfold {
    progress: Tween,
    height: Height,
    /// The content's height and the field's as last drawn, the latter with its own row.
    drawn_h: Rc<Cell<Pixels>>,
    field_h: Rc<Cell<Pixels>>,
    /// The rows the field had at that height.
    field_rows: Rc<Cell<usize>>,
    /// Where the field's text was last drawn.
    view: Rc<Cell<TextView>>,
    /// The text the field last held, drawn while it fades out.
    ghost: SharedString,
}

impl Default for Unfold {
    fn default() -> Self {
        Self {
            progress: Tween::new(Follow::KEYSTROKE),
            height: Height::default(),
            drawn_h: Rc::default(),
            field_h: Rc::default(),
            field_rows: Rc::default(),
            view: Rc::default(),
            ghost: SharedString::default(),
        }
    }
}

/// The part of the field the text showed in, from the field's top left, how high its lines were and where the text began:
/// above that part when the field was scrolled.
#[derive(Clone, Copy, Default)]
struct TextView {
    shown: Bounds<Pixels>,
    text_x: Pixels,
    text_y: Pixels,
    line_h: Pixels,
}

fn rows_of(wrapped: usize, fewest: usize) -> usize {
    wrapped.clamp(fewest.max(1), fewest.max(MAX_ROWS))
}

/// The height of the box's content on the way: from the height drawn when the way or the goal last changed, to the goal.
#[derive(Clone, Copy, Default)]
struct Height {
    /// The progress and height it runs from.
    from: (f32, f32),
    /// The progress and height it runs to.
    to: (f32, f32),
    /// The progress last drawn.
    at: f32,
}

impl Height {
    /// The height at progress `u` on the way to `goal`, where it is `target` high. `drawn` is what the last frame showed.
    fn step(&mut self, u: f32, goal: f32, target: f32, drawn: f32) -> f32 {
        if self.to != (goal, target) {
            let drawn = if drawn > 0.0 { drawn } else { target };
            (self.from, self.to) = ((self.at, drawn), (goal, target));
        }
        self.at = u;
        let (start, from) = self.from;
        let way = goal - start;
        if way.abs() < f32::EPSILON || u == goal {
            return target;
        }
        from + (target - from) * ((u - start) / way).clamp(0.0, 1.0)
    }
}

/// Whether the field has its own row. Any text counts, white space too: the caret never stands on the placeholder's row
/// with something in the field. An expanded field has its own row whatever it holds.
fn unfolded(value: &str, expanded: bool) -> bool {
    !value.is_empty() || expanded
}

fn ghost_of(value: &str) -> SharedString {
    if value.chars().nth(GHOST_CHARS).is_some() {
        SharedString::default()
    } else {
        value.to_owned().into()
    }
}

/// The placeholder for a box that is `narrow`: the longest one that `fits` on one line.
fn placeholder_for(narrow: bool, fits: impl Fn(&str) -> bool) -> &'static str {
    if !narrow {
        return PLACEHOLDER;
    }
    SHORT_PLACEHOLDERS.into_iter().find(|words| fits(words)).unwrap_or(SHORT_PLACEHOLDERS[1])
}

impl Composer {
    /// The rows the field shows now: what its text wraps to, between the fewest and the most it was given.
    fn field_rows(&self, cx: &gpui::App) -> usize {
        rows_of(self.input.read(cx).display_map().wrap_row_count(), self.keys.rows)
    }

    /// The field's height with its own row, this frame: the height last drawn, plus the lines that came or went since.
    fn field_height(&self, cx: &gpui::App) -> f32 {
        let drawn = self.motion.unfold.field_h.get() / px(1.0);
        if drawn <= 0.0 {
            return 0.0;
        }
        let line = self.input.read(cx).line_height().map_or(0.0, |h| h / px(1.0));
        drawn + (self.field_rows(cx) as f32 - self.motion.unfold.field_rows.get() as f32) * line
    }

    /// "+", `field` and the buttons as one row, or the field above them. `held` keeps the content at its reckoned height
    /// at rest too (a new session, whose column is placed by it). Returns the content and its height.
    pub(crate) fn box_content(&mut self, field: AnyElement, held: bool, window: &mut Window, cx: &mut Context<Self>) -> (Div, f32) {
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

        self.fit_placeholder(send_w, window, cx);

        let row = COMPOSER_BUTTON;
        let goal = if own_row { 1.0 } else { 0.0 };
        let field_h = self.field_height(cx);
        let target = if own_row { field_h.max(row) + row } else { row };
        let drawn = self.motion.unfold.drawn_h.get() / px(1.0);
        let height = self.motion.unfold.height.step(u, goal, target, drawn);
        let moving = u != goal;
        let fixed = moving || held;
        // The room above the buttons: the field and the departing text are cut to it on the way.
        let room = (height - row * u).max(0.0);

        let (seen, seen_rows, view, input, id) = (
            self.motion.unfold.field_h.clone(),
            self.motion.unfold.field_rows.clone(),
            self.motion.unfold.view.clone(),
            self.input.clone(),
            cx.entity_id(),
        );
        let (rows, min_rows) = (input.clone(), self.keys.rows);
        let measure = canvas(
            move |drawn, window, cx| {
                if own_row {
                    seen_rows.set(rows_of(rows.read(cx).display_map().wrap_row_count(), min_rows));
                    if seen.replace(drawn.size.height) != drawn.size.height {
                        window.defer(cx, move |_, cx| cx.notify(id));
                    }
                }
            },
            move |drawn, _, _, cx| {
                // Painted after the field: this is what its text shows now.
                let input = input.read(cx);
                if let Some(text) = input.text_bounds().filter(|_| own_row && !input.value().is_empty()) {
                    let shown = input.input_bounds();
                    view.set(TextView {
                        shown: Bounds::new(shown.origin - drawn.origin, shown.size),
                        text_x: text.origin.x - shown.origin.x,
                        text_y: input.scroll_offset().y,
                        line_h: input.line_height().unwrap_or_default(),
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let field = div()
            .relative()
            .min_w_0()
            .flex_shrink_0()
            .when(!own_row, |el| el.ml(px(row + BUTTON_GAP)).mr(px(send_w + BUTTON_GAP)))
            .opacity(if own_row { u } else { 1.0 - u })
            .child(field)
            .child(measure);

        let (width, drawn_h, id) = (self.keys.field_w.clone(), self.motion.unfold.drawn_h.clone(), cx.entity_id());
        let span = canvas(
            move |drawn, window, cx| {
                drawn_h.set(drawn.size.height);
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
        // The same three boxes in either state, so the field keeps its place in the tree.
        let content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .when(fixed, |el| el.h(px(height)))
            .child(div().when(fixed && !own_row, |el| el.flex_1()))
            .child(div().flex_shrink_0().when(fixed && own_row, |el| el.h(px(room)).overflow_hidden()).child(field))
            .child(div().flex_shrink_0().h(px(if own_row { row * u } else { 0.0 })))
            .children(self.ghosts(&value, own_row, u, room, cx))
            .child(buttons)
            .child(span);
        (content, height)
    }

    /// Gives the field the placeholder that fits between "+" and the send button.
    fn fit_placeholder(&mut self, send_w: f32, window: &mut Window, cx: &mut Context<Self>) {
        let boxed = self.panels.composer.get().size.width;
        let narrow = boxed > px(0.0) && boxed < px(NARROW_W);
        let width = self.keys.field_w.get() / px(1.0) - (COMPOSER_BUTTON + send_w + 2.0 * BUTTON_GAP) - 2.0 * TEXT_INSET;
        let words = placeholder_for(narrow, |words| wrapped_lines(words, TEXT_BODY, width.max(1.0), window, cx) <= 1);
        if self.keys.placeholder != words {
            self.keys.placeholder = words;
            self.input.update(cx, |input, cx| input.set_placeholder(words, window, cx));
        }
    }

    /// What is on its way out, as a picture over the box: the placeholder where it stood, or the text that was there.
    fn ghosts(&self, value: &str, own_row: bool, u: f32, room: f32, cx: &Context<Self>) -> Option<Div> {
        let t = Tokens::of(cx);
        let layer = div().absolute().top_0().left_0().w_full().overflow_hidden().text_size(px(TEXT_BODY));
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
                .child(div().min_w_0().truncate().child(self.keys.placeholder));
            Some(layer.h_full().child(text))
        } else if !own_row && u > 0.0 {
            // The text as it was last shown, scrolled where it was.
            let view = self.motion.unfold.view.get();
            let text = div()
                .absolute()
                .left(view.text_x)
                .top(view.text_y)
                .w(view.shown.size.width - px(TEXT_RIGHT_MARGIN))
                .line_height(view.line_h)
                .text_color(t.fg)
                .opacity(u)
                .child(self.motion.unfold.ghost.clone());
            let shown = div()
                .absolute()
                .left(view.shown.origin.x)
                .top(view.shown.origin.y)
                .w(view.shown.size.width)
                .h(view.shown.size.height)
                .overflow_hidden()
                .child(text);
            Some(layer.h(px(room)).child(shown))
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

    /// Draws the way to `goal` over `steps`, `target` high, and returns the heights shown.
    fn walk(height: &mut Height, drawn: &mut f32, goal: f32, target: f32, steps: &[f32]) -> Vec<f32> {
        steps
            .iter()
            .map(|&u| {
                *drawn = height.step(u, goal, target, *drawn);
                *drawn
            })
            .collect()
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_turn_round_starts_from_the_height_on_screen() {
        // One line (the field is one row high) and several.
        for field in [32.0, 160.0] {
            let (mut height, mut drawn) = (Height::default(), 0.0);
            walk(&mut height, &mut drawn, 0.0, 32.0, &[0.0]);
            let open = walk(&mut height, &mut drawn, 1.0, field + 32.0, &[0.0, 0.5]);
            assert!(close(open[0], 32.0), "nothing moves on the first frame: {open:?}");
            let half = open[1];
            let back = walk(&mut height, &mut drawn, 0.0, 32.0, &[0.5, 0.25, 0.0]);
            assert!(close(back[0], half), "{back:?}");
            assert!(close(back[2], 32.0), "{back:?}");
        }
    }

    #[test]
    fn typing_during_the_fold_of_a_long_text_does_not_jump() {
        let (mut height, mut drawn) = (Height::default(), 0.0);
        walk(&mut height, &mut drawn, 1.0, 192.0, &[1.0]);
        let fold = walk(&mut height, &mut drawn, 0.0, 32.0, &[1.0, 0.6]);
        assert!(close(fold[0], 192.0));
        let back = walk(&mut height, &mut drawn, 1.0, 64.0, &[0.6, 1.0]);
        assert!(close(back[0], fold[1]), "{back:?}");
        assert!(close(back[1], 64.0));
    }

    #[test]
    fn a_line_count_that_arrives_late_bends_the_way_without_a_jump() {
        let (mut height, mut drawn) = (Height::default(), 0.0);
        walk(&mut height, &mut drawn, 0.0, 32.0, &[0.0]);
        // A paste into the empty field: its height is known one frame later.
        let first = walk(&mut height, &mut drawn, 1.0, 64.0, &[0.0, 0.3]);
        let then = walk(&mut height, &mut drawn, 1.0, 192.0, &[0.3, 0.6, 1.0]);
        assert!(close(then[0], first[1]), "{then:?}");
        assert!(then[1] > then[0] && then[1] < 192.0);
        assert!(close(then[2], 192.0));
    }

    #[test]
    fn a_text_longer_than_the_picture_may_be_is_not_drawn() {
        assert_eq!(ghost_of(&"é".repeat(GHOST_CHARS)).chars().count(), GHOST_CHARS);
        assert!(ghost_of(&"é".repeat(GHOST_CHARS + 1)).is_empty());
    }

    #[test]
    fn a_narrow_box_takes_the_longest_placeholder_that_fits() {
        assert_eq!(placeholder_for(false, |_| false), PLACEHOLDER);
        assert_eq!(placeholder_for(true, |_| true), "Message Fugue");
        assert_eq!(placeholder_for(true, |words| words.len() < 10), "Message");
        assert_eq!(placeholder_for(true, |_| false), "Message");
    }
}
