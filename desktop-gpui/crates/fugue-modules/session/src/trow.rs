//! One row of the host's projection (FUG-409): picks the renderer for the row's `type` and applies the shared column
//! width. The client draws what the host decided and never classifies: a row, a group and a fold arrive as such.

use gpui::prelude::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{canvas, div, point, AnyElement, App, Bounds, Pixels, SharedString, WeakEntity, Window};
use ui_kit::px;

use fugue_store::{Lit, RowsState, SubagentsStore, Transcript, TranscriptRowRecord};
use ui_kit::{fade_in, grow, COLUMN, GAP_MESSAGE, GAP_QUIET, GAP_THOUGHT};

use crate::{trow_message, trow_quiet, trow_work};

/// How much of the item before a sent message stays in sight (design 5.4).
pub(crate) const CONTEXT_ABOVE: f32 = 64.0;

/// Callback that opens the Inbox slot focused on a request/item id.
pub type OpenInboxFn = Rc<dyn Fn(String, &mut App)>;

/// Callback that opens the subagent list on one run (FUG-592).
pub type OpenRunFn = Rc<dyn Fn(String, &mut App)>;

pub use fugue_docview::HoldFn;

/// The list a row is in, for what draws below the row and outlives its `Ctx`.
#[derive(Clone)]
pub struct RowList {
    pub transcript: WeakEntity<Transcript>,
    pub run: Option<WeakEntity<SubagentsStore>>,
}

impl RowList {
    pub fn request_local_images(&self, item_id: &str, paths: Vec<String>, cx: &mut App) {
        match &self.run {
            Some(run) => drop(run.update(cx, |s, _| paths.iter().for_each(|path| s.request_local_image(item_id, path)))),
            None => drop(self.transcript.update(cx, |t, _| paths.iter().for_each(|path| t.request_local_image(item_id, path)))),
        }
    }

    /// Asks for the thumbnails of a message's images. Only the session's own list shows them.
    pub fn request_attachments(&self, item_id: &str, indices: &[u32], cx: &mut App) {
        if self.run.is_none() {
            drop(self.transcript.update(cx, |t, cx| indices.iter().for_each(|index| t.request_attachment(item_id, *index, cx))));
        }
    }

    pub fn request_remote_image(&self, item_id: &str, src: &str, cx: &mut App) {
        match &self.run {
            Some(run) => drop(run.update(cx, |s, cx| s.request_remote_image(item_id, src, cx))),
            None => drop(self.transcript.update(cx, |t, cx| t.request_remote_image(item_id, src, cx))),
        }
    }
}

/// What a row's renderer needs: the state that holds the host's rows, items and texts, the model to ask for a toggle,
/// and the row's place in the list (the scroller measures it again when it opens).
pub struct Ctx<'a> {
    pub state: &'a RowsState,
    pub this: &'a WeakEntity<Transcript>,
    pub ix: usize,
    /// The model that holds the "Copied" states (FUG-551).
    pub model: &'a Transcript,
    /// Opens the Inbox slot when a waiting row's action button is clicked (FUG-556).
    pub open_inbox: OpenInboxFn,
    /// Opens the run a SendMessage row resumed; `None` inside a run's own transcript.
    pub open_run: Option<OpenRunFn>,
    /// Shows a file the transcript names in the Code slot (FUG-496).
    pub open_file: fugue_docview::OpenFile,
    /// The subagents list, when the row is in a run's transcript and not the session's (FUG-654).
    pub run: Option<&'a WeakEntity<SubagentsStore>>,
    /// Holds the list this row is in; a link press calls it.
    pub hold: HoldFn,
    /// What of this list sweeps in this frame while the agent works (FUG-706).
    pub shimmer: &'a Lit,
    /// Nothing moves: see `ui_kit::motion_off`.
    pub still: bool,
}

impl Ctx<'_> {
    /// The list this row is in.
    pub fn list(&self) -> RowList {
        RowList { transcript: self.this.clone(), run: self.run.cloned() }
    }

    /// A closure that opens or closes the group or fold with this key; `default` is the host's `open_by_default`.
    pub fn toggler(&self, key: &str, default: bool) -> impl Fn(&mut App) + 'static {
        let (list, key, ix) = (self.list(), key.to_owned(), self.ix);
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.toggle_open(&key, default, ix, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.toggle_open(&key, default, ix, cx))),
        }
    }

    /// A closure that copies the message's markdown as the store holds it at the click, and starts "Copied".
    pub fn copy(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id) = (self.list(), item_id.to_owned());
        move |cx: &mut App| match &list.run {
            Some(run) => {
                let text = run.read_with(cx, |s, _| s.state().detail_rows().copy_source(&id)).ok().flatten();
                if let Some(text) = text {
                    list.transcript.update(cx, |t, cx| t.copy_text(&id, text, cx)).ok();
                }
            }
            None => drop(list.transcript.update(cx, |t, cx| t.copy_message(&id, cx))),
        }
    }

    pub fn is_copied(&self, item_id: &str) -> bool {
        self.model.is_copied(item_id)
    }

    /// A closure that asks for the whole text of the message of `item_id` (its "Show more").
    pub fn show_more(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id) = (self.list(), item_id.to_owned());
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.show_more(&id, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.show_more(&id, cx))),
        }
    }

    /// A closure that copies arbitrary detail text and starts the 2-second "Copied" feedback.
    pub fn copy_text(&self, key: &str, text: String) -> impl Fn(&mut App) + 'static {
        let (this, key) = (self.this.clone(), key.to_owned());
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.copy_text(&key, text.clone(), cx)).ok();
        }
    }

    /// A closure that asks for `TranscriptItemDetail` with `full = true`.
    pub fn request_full(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id) = (self.list(), item_id.to_owned());
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.request_full_detail(&id, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.request_full_detail(&id, cx))),
        }
    }

    pub fn toggle_detail_wrap(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id, ix) = (self.list(), item_id.to_owned(), self.ix);
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.toggle_detail_wrap(&id, ix, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.toggle_detail_wrap(&id, ix, cx))),
        }
    }

    pub fn toggle_detail_table_raw(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id, ix) = (self.list(), item_id.to_owned(), self.ix);
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.toggle_detail_table_raw(&id, ix, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.toggle_detail_table_raw(&id, ix, cx))),
        }
    }

    pub fn toggle_detail_mcp_details(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (list, id, ix) = (self.list(), item_id.to_owned(), self.ix);
        move |cx: &mut App| match &list.run {
            Some(run) => drop(run.update(cx, |s, cx| s.toggle_detail_mcp_details(&id, ix, cx))),
            None => drop(list.transcript.update(cx, |t, cx| t.toggle_detail_mcp_details(&id, ix, cx))),
        }
    }

    /// A closure that opens a vendor's link and holds the view.
    pub fn open_public(&self, link: String) -> impl Fn(&mut App) + 'static {
        let hold = Arc::clone(&self.hold);
        move |cx: &mut App| {
            hold(cx);
            fugue_docview::open_public(&link, cx);
        }
    }

    pub fn open_inbox(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (cb, id) = (Rc::clone(&self.open_inbox), item_id.to_owned());
        move |cx: &mut App| cb(id.clone(), cx)
    }

    /// A closure that asks for the waiting message of `item_id` to be taken now.
    pub fn send_now(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (this, id) = (self.this.clone(), item_id.to_owned());
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.send_now(&id, cx)).ok();
        }
    }

    pub fn background_task(&self, item_id: &str) -> impl Fn(&mut App) + 'static {
        let (this, id) = (self.this.clone(), item_id.to_owned());
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.background_task(&id, cx)).ok();
        }
    }

    pub fn stop_task(&self, task_id: &str) -> impl Fn(&mut App) + 'static {
        let (this, id) = (self.this.clone(), task_id.to_owned());
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.stop_task(&id, cx)).ok();
        }
    }

    pub fn interrupt_session(&self) -> impl Fn(&mut App) + 'static {
        let this = self.this.clone();
        move |cx: &mut App| {
            this.update(cx, |t, cx| t.interrupt_session(cx)).ok();
        }
    }
}

/// Asks the list for some of the item before this row, in the frame that puts the row at the top of the view.
fn room_above(transcript: WeakEntity<Transcript>) -> impl IntoElement {
    let ask = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let top = point(bounds.left(), bounds.top() - px(CONTEXT_ABOVE));
        window.request_autoscroll(Bounds::from_corners(top, bounds.origin));
        cx.defer(move |cx| {
            transcript.update(cx, |t, cx| t.landed(cx)).ok();
        });
    };
    canvas(ask, |_, _, _, _| {}).absolute().top_0().left_0()
}

/// Whether this row is the first under a message: it stands where the words that waited for it stood, so a thought
/// takes their gap. Prose keeps the gap of a message, and steps down to it.
fn answers_first(ctx: &Ctx) -> bool {
    let above = ctx.state.rows().get(..ctx.ix).unwrap_or_default();
    // A run's first step stands under its prompt or its model line.
    let above = above.iter().rev().find(|above| !above.preamble);
    above.is_some_and(|above| matches!(above.r#type.as_str(), "user" | "prompt" | "model"))
}

pub fn render(row: &TranscriptRowRecord, ctx: &Ctx, cx: &App) -> AnyElement {
    let (body, top) = match row.r#type.as_str() {
        "user" => (trow_message::user(row, ctx, cx), GAP_MESSAGE),
        "assistant" => (trow_message::assistant(row, ctx, cx), GAP_MESSAGE),
        "reasoning" => (trow_quiet::reasoning(row, ctx, cx), if answers_first(ctx) { GAP_QUIET } else { GAP_THOUGHT }),
        "work" => (trow_work::group(row, ctx, cx), GAP_QUIET),
        _ => (trow_quiet::other(row, ctx, cx), GAP_QUIET),
    };
    let Some(body) = body else { return div().into_any_element() };
    let key = row.key.clone();
    // A run's rows are drawn with the session's model, which knows nothing of that list.
    let landing = ctx.run.is_none() && ctx.model.is_landing(&row.key);
    let drawn = div()
        .debug_selector(move || format!("transcript-row:{key}"))
        .w_full()
        .pt(px(top))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(COLUMN)).child(body))
        .when(landing, |row| row.relative().child(room_above(ctx.this.clone())));
    // A row that arrived live a moment ago fades in; without motion, or once the fade is over, it is drawn as is.
    let fade = ctx.model.row_fade(&row.key, ctx.still);
    // Its height slides when it changes, and from nothing when it has just arrived. A message that was sent takes its
    // place at once: the view is put by it.
    let arriving = fade.is_some() && !landing && row.r#type != "user";
    let content = match fade {
        // The same length on every frame: the animation keeps its start, so the wait and the rise are measured from it.
        Some(fade) => {
            let id = SharedString::from(format!("enter:{}", row.key));
            fade_in(drawn, id, Duration::from_millis(fade.total_ms()), move |t| fade.opacity(t))
        }
        None => drawn.into_any_element(),
    };
    // Outside the fade: the fade goes away when it is over, and what slides has to stay the same block then.
    grow(SharedString::from(format!("grow:{}", row.key)), content).arriving(arriving).into_any_element()
}
