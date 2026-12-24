//! The composer of a new session (FUG-606): in the middle of the slot under the session's title, with its lower edge
//! still while the field grows to its full rows. The title and the box are one column the composer draws itself, so the
//! column can be moved up in the same frame as the box gets taller.

use gpui::prelude::*;
use gpui::{canvas, div, App, Context, Div, Entity, SharedString};
use gpui_component::v_flex;

use ui_kit::{px, Tokens, COMPOSER_BUTTON, COMPOSER_MAX_W, GUTTER, TEXT_BODY};

use crate::composer::{Composer, MAX_ROWS};

/// What stands over a new session's composer.
#[derive(Clone)]
pub(crate) struct Heading {
    title: SharedString,
    workspace: SharedString,
}

/// A new session: the title and the composer in the middle of the slot, where there is no transcript yet.
pub fn centered(
    title: impl Into<SharedString>,
    workspace: impl Into<SharedString>,
    composer: &Entity<Composer>,
    cx: &mut App,
) -> impl IntoElement {
    let heading = Heading { title: title.into(), workspace: workspace.into() };
    composer.update(cx, |composer, _| composer.heading = Some(heading));
    let column =
        div().w_full().px(px(GUTTER)).flex().justify_center().child(div().w_full().max_w(px(COMPOSER_MAX_W)).child(composer.clone()));
    ui_kit::centered_scroll(("draft", composer.entity_id()), column)
}

/// How the column makes room for a box whose content is `extra` over one row: the space still kept over the box, one
/// row at rest, and how much higher than its resting height the column is once that is used up.
fn room(extra: f32) -> (f32, f32) {
    ((COMPOSER_BUTTON - extra).max(0.0), (extra - COMPOSER_BUTTON).max(0.0))
}

/// How far the centred column moves up so that the box's lower edge stays where it was at rest. The column is `over` its
/// resting height, of which up to `cap` (the field at its full rows) is made up for; `free` is the room over the column
/// at rest. With less room the column stops at the top and the rest grows downward, into the scroll.
fn lift(over: f32, cap: f32, free: f32) -> f32 {
    over.min(cap).min(2.0 * free - over).max(0.0)
}

impl Composer {
    /// `root`, a new session's composer whose box content is `height` high, under its title.
    pub(crate) fn drafted(&self, root: Div, height: f32, cx: &Context<Self>) -> Div {
        let Some(heading) = self.heading.clone() else { return root };
        let t = Tokens::of(cx);
        let (kept, over) = room((height - COMPOSER_BUTTON).max(0.0));
        let line = self.input.read(cx).line_height().map_or(0.0, |h| h / px(1.0));
        let cap = (MAX_ROWS - 1) as f32 * line;
        let slot = self.keys.slot_h.get() / px(1.0);
        let free = ((slot - self.keys.draft_rest.get()) / 2.0).max(0.0);
        let (rest, id) = (self.keys.draft_rest.clone(), cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                // The column as it would stand with the box at rest.
                let now = drawn.size.height / px(1.0) - over;
                if (rest.replace(now) - now).abs() > 0.5 {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        v_flex()
            .relative()
            .w_full()
            .items_center()
            .gap_4()
            .mt(px(-lift(over, cap, free)))
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_size(px(TEXT_BODY * 1.6)).text_color(t.fg).child(heading.title))
                    .child(div().text_size(px(TEXT_BODY)).text_color(t.fg_muted).child(heading.workspace)),
            )
            .child(v_flex().w_full().child(div().h(px(kept))).child(root))
            .child(measure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the column's top and the box's lower edge are, in a slot 600 high with a column 200 high at rest.
    fn drawn(extra: f32) -> (f32, f32) {
        let (slot, rest) = (600.0, 200.0);
        let (kept, over) = room(extra);
        let height = rest - COMPOSER_BUTTON + kept + extra;
        assert_eq!(height, rest + over);
        let up = lift(over, 112.0, (slot - rest) / 2.0);
        let top = ((slot - (height - up)) / 2.0).max(0.0) - up;
        (top, top + height)
    }

    #[test]
    fn the_lower_edge_stays_while_the_field_has_room_and_rows() {
        for extra in [0.0, 16.0, 32.0, 80.0, 144.0] {
            assert_eq!(drawn(extra).1, 400.0, "{extra}");
        }
    }

    #[test]
    fn nothing_goes_over_the_top_of_the_slot() {
        // Expanded far past the room: the column stops at the top and grows downward.
        for extra in [200.0, 300.0, 432.0, 700.0] {
            assert!(drawn(extra).0 >= 0.0, "{extra}");
        }
        // A short slot has no room at all.
        assert_eq!(lift(96.0, 112.0, 0.0), 0.0);
        assert_eq!(lift(96.0, 112.0, 60.0), 24.0);
    }
}
