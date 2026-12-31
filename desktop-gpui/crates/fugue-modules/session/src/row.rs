//! One transcript row: picks the renderer for the item's kind and applies the shared column width.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, WeakEntity};

use crate::{row_diff, row_markdown, row_plain, row_tool, row_user};
use fugue_store::{Item, Kind, Transcript};
use ui_kit::px;

/// The transcript column stays readable on a wide window instead of stretching edge to edge. Nothing a Session draws is
/// wider, which tells the frame how much of a moving slot's body is empty margin.
pub const READING_COLUMN: f32 = 820.0;

pub fn render(
    item: &Item,
    expanded: bool,
    transcript: &WeakEntity<Transcript>,
    on_toggle: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let held = transcript.clone();
    let hold: crate::trow::HoldFn = std::sync::Arc::new(move |cx| {
        held.update(cx, |t, cx| t.hold_view(cx)).ok();
    });
    let copy = |id: u64| crate::md_bridge::code_copy(transcript, hold.clone(), format!("item-{id}").into(), "".into());
    // The synthetic demo writes one reply at a time.
    let whole = transcript.read_with(cx, |t, _| !t.is_growing(item.id)).unwrap_or(true);
    let body = match &item.kind {
        Kind::User(text) => row_user::render(item.id, text, cx).into_any_element(),
        Kind::Assistant(text) => row_markdown::render(("assistant", item.id), text, copy(item.id), whole, cx).into_any_element(),
        Kind::Code(text) => row_markdown::render(("code", item.id), text, copy(item.id), whole, cx).into_any_element(),
        Kind::Tool(tool) => row_tool::render(item.id, tool, expanded, on_toggle, cx).into_any_element(),
        Kind::Diff(diff) => row_diff::render(item.id, diff, cx).into_any_element(),
        Kind::Plain(text) => row_plain::render(item.id, text, cx).into_any_element(),
    };
    // Tool rows sit close together as a group; prose and blocks get air above them.
    let top = if matches!(item.kind, Kind::Tool(_)) { 2.0 } else { 16.0 };
    div().w_full().pt(px(top)).flex().justify_center().child(div().w_full().max_w(px(READING_COLUMN)).child(body)).into_any_element()
}
