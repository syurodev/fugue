//! The turn the CLI aborted so that a waiting message reaches the model (Send now). The CLI answers the request before
//! that turn's result, and the result, an `error_during_execution`, then reads as that of a stopped turn and not as a
//! failure. Both are read here, in the order of the CLI's output.

use super::Normalizer;
use crate::{send_now_answer, SEND_NOW_ID_PREFIX};
use fugue_vendor_contract::SendNow;

const ABORTED: &str = "error_during_execution";

impl Normalizer {
    pub(super) fn note_send_now(&mut self, request_id: &str, payload: Option<&str>) {
        if request_id.starts_with(SEND_NOW_ID_PREFIX) && payload.is_some_and(|p| send_now_answer(p) == SendNow::Stopped) {
            self.send_now_stopped = self.current_turn();
        }
    }

    /// Whether the result of `turn` is the abort that was asked for. The mark holds for one result only.
    pub(super) fn aborted_for_send(&mut self, turn: &str, subtype: &str) -> bool {
        std::mem::take(&mut self.send_now_stopped) == turn && subtype == ABORTED
    }
}
