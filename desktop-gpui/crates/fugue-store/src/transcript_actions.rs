//! The model half of the action line (FUG-551): the clipboard write of a copy, how long "Copied" shows, and the
//! timers that end it. The rules are in `message_actions.rs`.

use std::collections::HashMap;
use std::time::Duration;

use gpui::{ClipboardItem, Context, Task};

use crate::clock::Clock;
use crate::message_actions::{Copied, COPIED_MS};
use crate::transcript::Transcript;

/// What the action lines of one transcript hold. A timer is a task of the model, so it ends with the model (a
/// closed session) and a second copy of a message replaces the first timer, which cancels it.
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
}

impl Transcript {
    /// Puts `text` on the clipboard and shows the host's "Copied" for 2 seconds on the message `item_id`.
    pub fn copy_message(&mut self, item_id: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.actions.copied.mark(item_id, Clock::system().now_ms);
        let id = item_id.to_owned();
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(COPIED_MS as u64)).await;
            this.update(cx, |t, cx| {
                t.actions.copied.expire(Clock::system().now_ms);
                cx.notify();
            })
            .ok();
        });
        self.actions.timers.insert(id, timer);
        cx.notify();
    }

    /// Whether the message shows "Copied" now.
    pub fn is_copied(&self, item_id: &str) -> bool {
        self.actions.copied.is_copied(item_id, Clock::system().now_ms)
    }
}
