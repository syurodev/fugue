//! The delivery states of messages (FUG-684), to be seen without a host: `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1
//! FUGUE_DEMO_STATES=1` draws an answer that was cut off, a message not delivered, one maybe not delivered and one that
//! waits, with "Send now", and a second one that waits with an image. The words are made up here, standing in for the
//! host's.

use fugue_hostlink::pb::transcript::{TranscriptRowChip, TranscriptRowItem};
use fugue_hostlink::RowsWindow;
use gpui::Context;

use crate::demo_attachments::sent_files;
use crate::demo_rows::{message, row, words};
use crate::send_now::{SendNowWords, WAITING};
use crate::transcript::Transcript;

fn marked(mut item: TranscriptRowItem, kind: &str, label: &str, tooltip: &str) -> TranscriptRowItem {
    if let Some(spec) = item.spec.as_mut() {
        spec.chips = vec![TranscriptRowChip { kind: kind.into(), label: label.into(), tooltip: tooltip.into() }];
    }
    item
}

fn with_picture(mut item: TranscriptRowItem) -> TranscriptRowItem {
    if let Some(spec) = item.spec.as_mut() {
        spec.attachments = sent_files("one");
    }
    item
}

fn window() -> RowsWindow {
    let items = vec![
        message("u1", 1, words("Run the whole test suite and tell me what fails.", "09:31", true)),
        marked(
            message("a1", 2, words("Two tests fail so far. The first one reads a file that", "09:32", true)),
            "cut_off",
            "Cut off",
            "The session ended before this was finished.",
        ),
        marked(
            message("u2", 3, words("Skip the slow ones.", "09:33", true)),
            "not_delivered",
            "Not delivered",
            "Claude did not take this message.",
        ),
        marked(
            message("u3", 4, words("And keep the logs.", "09:34", true)),
            "not_delivered",
            "Maybe not delivered",
            "The session ended before Claude said what became of this message.",
        ),
        message("u4", 5, words("Run them again.", "09:36", true)),
        message("a2", 6, words("Running the suite now. It takes a few minutes.", "09:36", true)),
        marked(
            message("u5", 7, words("Also check the lint warnings while that runs, and leave the generated files alone.", "09:37", true)),
            WAITING,
            "Waiting",
            "Claude takes this message at the next break in its work.",
        ),
        marked(
            with_picture(message("one", 8, words("And this is how the end of the list jumps.", "09:38", true))),
            WAITING,
            "Waiting",
            "Claude takes this message at the next break in its work.",
        ),
    ];
    let rows = vec![
        row("u1", "user", ""),
        row("a1", "assistant", "Sonnet 5.6 \u{00b7} 12s"),
        row("u2", "user", ""),
        row("u3", "user", ""),
        row("u4", "user", ""),
        row("a2", "assistant", ""),
        row("u5", "user", ""),
        row("one", "user", ""),
    ];
    let end = items.len() as u64;
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: end,
        start_sequence: 1,
        end_sequence: end,
        partial_turn: false,
    }
}

impl Transcript {
    pub(crate) fn demo_states(session_id: &str, cx: &mut Context<Self>) -> Self {
        let mut this = Self::demo_pictures(cx);
        this.seed(session_id, window(), cx);
        let tooltip = "Claude stops what it is doing and takes your waiting messages now. A running command may be cut off.";
        this.set_send_now(SendNowWords { label: "Send now".into(), tooltip: tooltip.into() }, cx);
        this
    }
}
