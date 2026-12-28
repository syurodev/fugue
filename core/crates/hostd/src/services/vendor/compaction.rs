//! The context panel's Compact: whether the host offers it, and why it cannot be pressed now. One rule serves the
//! composer state and the send (`SendRequest.compaction`), so what was drawn a moment ago is asked again on the press.
//! The compaction itself is the vendor's own `/compact`, sent as any message is.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::composer::{bare_command_name, is_stopped_state};

use super::failure::Failed;
use super::ops::Message;
use super::view::View;
use super::VendorSessions;

/// The vendor's command, as typed.
const COMMAND: &str = "compact";
const TURN_RUNS: &str = "Wait for the turn to finish.";
const COMPACTING: &str = "A compaction is running.";
const NOT_READY: &str = "The session is not ready yet.";
const LOCKED: &str = "The vault is locked. Unlock it to continue.";
const NOTHING: &str = "There is nothing to compact yet.";
const UNREADABLE: &str = "The conversation could not be read.";
const NOT_OFFERED: &str = "Compact is not available for this session now.";

impl VendorSessions {
    /// `None`: not offered (no live process, or its vendor lists no `compact` command). Else the reason it cannot be
    /// pressed now, empty when it can. What cannot be read is not compacted.
    pub(super) async fn compaction(&self, view: &View) -> Option<&'static str> {
        let live = self.live(&view.session_id)?;
        let listed = live.session.slash_commands().iter().any(|c| bare_command_name(&c.name) == COMMAND);
        if !listed || is_stopped_state(&view.state) {
            return None;
        }
        if !self.unlocked() {
            return Some(LOCKED);
        }
        match view.state.as_str() {
            "ready" => {}
            "running" | "awaiting_approval" if view.activity == "compacting" => return Some(COMPACTING),
            "running" | "awaiting_approval" => return Some(TURN_RUNS),
            _ => return Some(NOT_READY),
        }
        Some(match self.transcripts.records().compactable(&view.session_id).await {
            Ok(true) => "",
            Ok(false) => NOTHING,
            Err(_) => UNREADABLE,
        })
    }

    /// Refuses a press whose offer is gone, with the host's sentence.
    pub(super) async fn still_compactable(&self, session: &str) -> Result<(), Failed> {
        let view = self.view(session).await?;
        match self.compaction(&view).await {
            Some("") => Ok(()),
            why => Err(Failed::user(Code::VendorSessionState, why.unwrap_or(NOT_OFFERED))),
        }
    }

    /// `Send` marked as the panel's Compact: only the vendor's command, alone.
    pub(super) async fn compact_command(self: &Arc<Self>, command_id: &str, message: Message) -> Result<(), Failed> {
        if message.text != format!("/{COMMAND}") || !message.attachments.is_empty() {
            return Err(Failed::new(Code::InvalidArgument, "a compaction is the vendor's compact command alone"));
        }
        self.send_as(command_id, message, true).await
    }
}
