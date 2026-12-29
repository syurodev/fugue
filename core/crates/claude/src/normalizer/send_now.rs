//! The turn the CLI aborts so that waiting messages reach the model (Send now). The CLI answers the request before
//! that turn's result, an `error_during_execution`, and then takes every waiting message into one reply with one
//! result. The host's turn goes on through both: it can be stopped, locked and asked for a permission as before.
//! A plain Stop ends in the same result, so only the mark kept here tells them apart.
//!
//! A `/compact` aborted for a waiting message ends in a `success` result instead: there the CLI's report that the
//! compaction was aborted stands for the aborted result.
//!
//! A Stop with a message waiting cancels it. The CLI may have begun to take it by then, and ends that with a second
//! aborted result: the turn ends with the last one, or when the CLI cancels the message it had not started.

use std::collections::HashSet;

use super::Normalizer;
use crate::wire::Obj;
use crate::{send_now_answer, SEND_NOW_ID_PREFIX};
use fugue_vendor_contract::{SendNow, TurnEnd};

const ABORTED: &str = "error_during_execution";
/// What the CLI says of a call it did not let run to its end, in the user's name.
const REJECTED: &str = "user-rejected";
const CUT_DURING: &str = "Stopped so your waiting message could be sent. It may have run in part.";
const CUT_BEFORE: &str = "Not run: Claude stopped so your waiting message could be sent.";

#[derive(Default)]
pub(super) struct Mark {
    /// The turn the CLI said it aborts, until that turn's next result.
    stopping: String,
    /// Since the CLI said so, it reported this turn's compaction as aborted.
    compaction_cut: bool,
    /// The turn the user asked to stop: nothing goes on in it.
    stop_asked: String,
    /// The turn that goes on for messages the CLI has not started yet.
    going_on: String,
    /// The turn whose message waited behind a turn of the CLI's own when it was stopped.
    behind: String,
    /// That stop asked the CLI to cancel its queued messages.
    cancelling: bool,
    /// The steered messages of this turn that the CLI started.
    started: HashSet<String>,
}

impl Normalizer {
    /// The host asks the CLI to stop `turn`, right before the request is written. Whether the request is also to
    /// cancel the queued messages: a message is still awaited and the CLI lists that it can.
    pub fn note_stop(&mut self, turn: &str, listed: bool) -> bool {
        self.send_now.stopping.clear();
        turn.clone_into(&mut self.send_now.stop_asked);
        // Kept over a second Stop, when the own turn may be over: turn ids are not used twice.
        if !self.vendor_turn.is_empty() && self.turn == turn {
            turn.clone_into(&mut self.send_now.behind);
        }
        // Behind a turn of the CLI's own a sent message waits too, and a Stop is to take it along.
        self.send_now.cancelling = listed && (self.steer_turns.len() > 0 || !self.vendor_turn.is_empty());
        self.send_now.cancelling
    }

    /// Whether the user asked to stop `turn`.
    pub fn stop_asked(&self, turn: &str) -> bool {
        self.send_now.stop_asked == turn
    }

    /// The turn the CLI runs that it began by itself; empty when there is none.
    pub fn own_turn(&self) -> &str {
        &self.vendor_turn
    }

    /// Whether the abort of the CLI's own turn `turn` is what a Stop asked for: a Stop of that turn, or of a message
    /// that waits behind it.
    pub(super) fn stopped_own(&self, turn: &str) -> bool {
        // An unset mark equals an empty turn: with no message waiting only the CLI's turn counts.
        let behind = !self.turn.is_empty() && self.stop_asked(&self.turn);
        self.vendor_turn == turn && (behind || self.stop_asked(turn))
    }

    /// The CLI dropped the message `uuid`, sent while a turn of its own ran: the host's turn of it gets no result.
    pub(super) fn send_dropped(&mut self, uuid: &str) -> Option<TurnEnd> {
        // A Stop may cancel it also after the CLI's own turn ended by itself. A message that was not behind one is
        // reported cancelled too when its turn is stopped, and the CLI has read it.
        let waited = !self.vendor_turn.is_empty() || self.send_now.behind == self.turn;
        if !waited || !self.send_turns.get_mut(uuid).is_some_and(|turn| *turn == self.turn) {
            return None;
        }
        self.send_turns.take(uuid);
        let turn = std::mem::take(&mut self.turn);
        // The CLI's own turn is aborted by the same Stop, and its result follows.
        if self.stop_asked(&turn) && !self.vendor_turn.is_empty() {
            self.send_now.stop_asked.clone_from(&self.vendor_turn);
        }
        Some(TurnEnd { turn_id: turn, outcome: "interrupted".to_owned(), undelivered: true, ..TurnEnd::default() })
    }

    pub(super) fn note_send_now(&mut self, request_id: &str, payload: Option<&str>) {
        let stops = request_id.starts_with(SEND_NOW_ID_PREFIX) && payload.is_some_and(|p| send_now_answer(p) == SendNow::Stopped);
        let turn = self.current_turn();
        if stops && !self.stop_asked(&turn) {
            self.send_now.stopping = turn;
            self.send_now.compaction_cut = false;
        }
    }

    /// The CLI reported the running compaction as aborted.
    pub(super) fn compaction_aborted(&mut self) {
        self.send_now.compaction_cut = !self.send_now.stopping.is_empty();
    }

    /// Whether the result of `turn` is the abort that was asked for. The mark holds for one result only. A result
    /// that came on its own as the request was written is none, unless it is that of the aborted compaction.
    pub(super) fn aborted_for_send(&mut self, turn: &str, subtype: &str) -> bool {
        let cut = std::mem::take(&mut self.send_now.compaction_cut);
        std::mem::take(&mut self.send_now.stopping) == turn && (subtype == ABORTED || (cut && self.awaits(turn)))
    }

    /// Whether `turn` goes on after a result: after the abort asked for while a message waits to be taken into it,
    /// and after any result of a stop that cancels, while the CLI has neither started nor cancelled such a message.
    pub(super) fn goes_on(&mut self, turn: &str, asked: bool) -> bool {
        let waits = if self.send_now.cancelling && self.stop_asked(turn) {
            self.steer_turns.iter().any(|(uuid, t)| t == turn && !self.send_now.started.contains(uuid))
        } else {
            asked && self.awaits(turn)
        };
        if waits {
            turn.clone_into(&mut self.send_now.going_on);
        }
        waits
    }

    /// The CLI started the steered message `uuid`.
    pub(super) fn message_started(&mut self, uuid: &str) {
        self.send_now.started.insert(uuid.to_owned());
    }

    /// The turn is over: what was kept of its messages goes.
    pub(super) fn messages_over(&mut self) {
        self.send_now.going_on.clear();
        self.send_now.started.clear();
    }

    /// The CLI took a message of `turn`: its own result ends the turn from here on.
    pub(super) fn message_taken(&mut self, turn: &str) {
        if self.send_now.going_on == turn {
            self.send_now.going_on.clear();
        }
    }

    /// Whether the turn went on for messages of which the CLI will now take none: no result is to come.
    pub(super) fn none_left(&mut self, turn: &str) -> bool {
        let none = self.send_now.going_on == turn && !self.awaits(turn);
        if none {
            self.send_now.going_on.clear();
        }
        none
    }

    fn awaits(&self, turn: &str) -> bool {
        self.steer_turns.values().any(|t| t == turn)
    }

    /// The host's words for the result of a call the CLI ended to take the waiting messages: its own text says the
    /// user refused the tool.
    pub(super) fn cut_for_send(&self, body: &Obj<'_>, id: &str) -> Option<&'static str> {
        if self.send_now.stopping.is_empty() {
            return None;
        }
        let calls = body.objects("tool_result_meta").ok()?;
        let call = calls.iter().find(|call| call.str("id").is_ok_and(|call| call == id))?;
        if call.str("non_execution_kind").ok()? != REJECTED {
            return None;
        }
        Some(if call.str("call_ended").is_ok_and(|ended| ended == "stopped_before_run") { CUT_BEFORE } else { CUT_DURING })
    }
}
