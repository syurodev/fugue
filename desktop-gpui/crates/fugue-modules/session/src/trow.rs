//! One row of the host's projection (FUG-409): picks the renderer for the row's `type` and applies the shared column
//! width. The client draws what the host decided and never classifies: a row, a group and a fold arrive as such.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, WeakEntity};

use fugue_store::{RowsState, Transcript, TranscriptRowRecord};

use crate::{trow_message, trow_quiet, trow_work};

/// The transcript column stays readable on a wide window instead of stretching edge to edge.
const COLUMN_MAX: f32 = 820.0;

/// What a row's renderer needs: the state that holds the host's rows, items and texts, the model to ask for a toggle,
/// and the row's place in the list (the scroller measures it again when it opens).
pub struct Ctx<'a> {
    pub state: &'a RowsState,
    pub this: &'a WeakEntity<Transcript>,
    pub ix: usize,
}

impl Ctx<'_> {
    /// A closure that opens or closes the group or fold with this key; `default` is the host's `open_by_default`.
    pub fn toggler(&self, key: &str, default: bool) -> impl Fn(&mut App) + 'static {
        let (this, key, ix) = (self.this.clone(), key.to_owned(), self.ix);
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.toggle_open(&key, default, ix, cx)).ok();
        }
    }
}

pub fn render(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> AnyElement {
    let (body, top) = match row.r#type.as_str() {
        "user" => (trow_message::user(row, ctx, cx), 16.0),
        "assistant" => (trow_message::assistant(row, ctx, cx), 16.0),
        "reasoning" => (trow_quiet::reasoning(row, ctx, cx), 4.0),
        "work" => (trow_work::group(row, ctx, cx), 6.0),
        _ => (trow_quiet::other(row, ctx, cx), 6.0),
    };
    let Some(body) = body else { return div().into_any_element() };
    div().w_full().pt(px(top)).flex().justify_center().child(div().w_full().max_w(px(COLUMN_MAX)).child(body)).into_any_element()
}
