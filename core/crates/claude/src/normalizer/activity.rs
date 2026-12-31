//! The live state of the running turn: never a transcript item and never stored.

use fugue_transcript::NoticeContent;
use fugue_vendor_contract::Observation;

use super::{Envelope, Frame, Normalizer, WARNING};
use crate::limits::MAX_ID_BYTES;
use crate::redact::cut;

impl Normalizer {
    pub(super) fn command_lifecycle(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(state) = frame.body.str("state") else { return self.unsupported(&frame.env, "command_lifecycle") };
        // Which message it speaks of; only a steered one is followed.
        let command = frame.body.str("command_uuid").unwrap_or_default();
        match state.as_str() {
            "queued" => self.activity.name = "queued".to_owned(),
            "started" => {
                self.end_activity("queued");
                return self.steer_started(&command);
            }
            // A steered message that is done was taken, also when nothing said so before.
            "completed" => {
                self.reset_activity();
                return self.steer_completed(&command);
            }
            "cancelled" | "discarded" => {
                self.reset_activity();
                let mut dropped = self.steer_dropped(&command);
                dropped.turn_end = dropped.turn_end.or_else(|| self.send_dropped(&command));
                return dropped;
            }
            "refused" => {
                self.reset_activity();
                // The vendor's own wording is never copied.
                let mut observation = self.system_notice(&frame.env, WARNING, "status", "Claude did not accept this message");
                let dropped = self.steer_dropped(&command);
                (observation.steer, observation.turn_end) = (dropped.steer, dropped.turn_end);
                return observation;
            }
            other => {
                let label = format!("command_lifecycle/{other}");
                return self.unsupported(&frame.env, &label);
            }
        }
        Observation::default()
    }

    pub(super) fn end_activity(&mut self, name: &str) {
        if self.activity.name == name {
            self.activity.name.clear();
        }
    }

    pub(super) fn permission_check(&mut self, frame: &Frame<'_>) -> Observation {
        let label = "system/permission_check_status";
        let Ok(status) = frame.body.str("status") else { return self.unsupported(&frame.env, label) };
        match status.as_str() {
            "checking" => self.activity.name = "checking_permission".to_owned(),
            "done" => self.end_activity("checking_permission"),
            other => {
                let label = format!("{label}/{}", cut(self.redactor.as_ref(), other, MAX_ID_BYTES));
                return self.unsupported(&frame.env, &label);
            }
        }
        Observation::default()
    }

    /// The increment is added; when only the running total is sent, the larger value wins.
    pub(super) fn thinking_tokens(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = body.int("estimated_tokens").and_then(|total| Ok((total, body.int("estimated_tokens_delta")?)));
        let Ok((total, delta)) = read else { return self.unsupported(&frame.env, "system/thinking_tokens") };
        if delta > 0 {
            self.activity.thinking_tokens = self.activity.thinking_tokens.saturating_add(delta);
        } else if total > self.activity.thinking_tokens {
            self.activity.thinking_tokens = total;
        }
        Observation::default()
    }

    /// Output from the model ends a requesting or status activity; `queued` ends on `started`. `requesting` lasts longer,
    /// until a frame that draws a row of the lead (`partial`: this frame made live text): the CLI sends the replay of the
    /// send and `message_start` between its `requesting` and the first block, and the host publishes the last of them, so
    /// the words that wait for the first row would never be seen (FUG-711).
    pub(super) fn clear_activity_on_output(&mut self, frame: &Frame<'_>, partial: bool) {
        if !matches!(frame.env.kind.as_str(), "assistant" | "user" | "stream_event") {
            return;
        }
        self.forget_status();
        if self.activity.name == "queued" || self.activity.name == "requesting" && draws_no_row(frame, partial) {
            return;
        }
        self.activity.name.clear();
    }

    /// A repeat of a status makes a new notice from here on. A compaction is open until the CLI, its turn or the
    /// stream says how it ended.
    pub(super) fn forget_status(&mut self) {
        self.status.take_if(|(_, status)| status != "compacting");
    }

    /// Attaches the activity when it differs from the one last reported.
    pub(super) fn report_activity(&mut self, observation: &mut Observation) {
        if self.activity != self.reported {
            self.reported.clone_from(&self.activity);
            observation.activity = Some(self.activity.clone());
        }
    }

    pub(super) fn conversation_reset(&mut self, env: &Envelope) -> Observation {
        self.reset_activity();
        let content = NoticeContent { text: "Conversation reset".to_owned(), ..NoticeContent::default() };
        super::records(vec![self.notice(env, super::INFO, "conversation_reset", content)])
    }
}

/// Whether the lead's transcript still waits for its row after this output frame: a subagent's frame, the replay of a
/// send, or a part of the stream with no text of the lead in it. An error of the stream ends the wait.
fn draws_no_row(frame: &Frame<'_>, partial: bool) -> bool {
    if frame.body.str("parent_tool_use_id").is_ok_and(|parent| !parent.is_empty()) {
        return true;
    }
    match frame.env.kind.as_str() {
        "user" => frame.body.bool("isReplay").is_ok_and(|replay| replay),
        "stream_event" => !partial && !frame.body.obj("event").and_then(|event| event.str("type")).is_ok_and(|kind| kind == "error"),
        _ => false,
    }
}
