//! The model half of the action line (FUG-551): the clipboard write of a copy, how long "Copied" shows, and the
//! task that ends it. The rules are in `message_actions.rs`.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{ClipboardItem, Context, Task};

use crate::clock::Clock;
use crate::message_actions::{copy_source, Copied, COPIED_MS};
use crate::transcript::Transcript;

/// What the action lines of one transcript hold. A timer is a task of the model, so it ends with the model (a
/// closed session) and a second copy of a message replaces the first task, which cancels it.
#[derive(Default)]
pub(crate) struct ActionState {
    copied: Copied,
    timers: HashMap<String, Task<()>>,
}

impl ActionState {
    pub(crate) fn clear(&mut self) {
        self.copied.clear();
        self.timers.clear();
    }

    fn finish(&mut self, item_id: &str) {
        self.copied.finish(item_id);
        self.timers.remove(item_id);
    }
}

impl Transcript {
    /// Copies the markdown the message shows now (read here, at the click) and shows the host's "Copied" for 2 seconds.
    pub fn copy_message(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(rows) = self.rows() else { return };
        let words = rows.item(item_id).and_then(|item| item.message.clone());
        let held = rows.text(item_id).map(|t| t.body.clone());
        let Some(text) = words.as_deref().and_then(|w| copy_source(w, held.as_deref())) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.actions.copied.mark(item_id);
        let id = item_id.to_owned();
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(COPIED_MS as u64)).await;
            this.update(cx, |t, cx| {
                t.actions.finish(&id);
                cx.notify();
            })
            .ok();
        });
        self.actions.timers.insert(item_id.to_owned(), timer);
        cx.notify();
    }

    /// Copies arbitrary detail text (diff, terminal, JSON, table CSV/JSON) and shows "Copied" for 2 seconds.
    pub fn copy_text(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.actions.copied.mark(key);
        let id = key.to_owned();
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(COPIED_MS as u64)).await;
            this.update(cx, |t, cx| {
                t.actions.finish(&id);
                cx.notify();
            })
            .ok();
        });
        self.actions.timers.insert(key.to_owned(), timer);
        cx.notify();
    }

    /// Whether the message or detail action shows "Copied" now.
    pub fn is_copied(&self, item_id: &str) -> bool {
        self.actions.copied.is_copied(item_id)
    }

    /// The wall clock in milliseconds, for the views that draw an elapsed time.
    pub fn now_ms(&self) -> i64 {
        Clock::system().now_ms
    }
}
