//! The sentence a failed composer call shows, chosen from the host's public error code (or the Connect code the
//! link kept) and nothing else: the host's own message never reaches a screen, so a prompt or a vendor's text a
//! message might echo cannot either. Ported from `failureText.ts` of the Electron composer, plus the few cases
//! this client adds (a prompt over the cap, a lost connection).

use crate::composer_model::ComposerState;

/// The sentence for a failure code. Unknown codes blame the request, not the connection.
pub fn failure_text(code: &str) -> &'static str {
    match code {
        "vendor.capacity" => "The vendor has no free capacity right now. Close an active session or try again in a moment.",
        "vendor.vault_locked" | "vault.locked" => "The vault is locked. Unlock it, then send again.",
        "vendor.not_installed" => "The vendor's CLI is not installed. Install it and refresh to start sessions.",
        "vendor.logged_out" | "vendor.needs_login" | "unauthenticated" => {
            "The vendor is signed out. Sign in from Accounts, then send again."
        }
        "account.paused" => "This account is paused until its vendor quota resets. Wait for reset or switch accounts.",
        "vendor.session_state" => "This session cannot take that now. Wait for the turn to end, or start a new session.",
        "session.detached" => "This session is detached after a host restart. Resume or close it.",
        "budget.exceeded" => "This run reached its budget limit. Extend the budget or end the run.",
        "rate_limited" | "resource_exhausted" => "Rate limit reached. Wait a moment, then send again.",
        "host.unavailable" | "unavailable" => "The host is not reachable. Your text is kept; send again when it is back.",
        // The call outlived the client's wait; the host may still be doing it, and a repeat attaches to it.
        "deadline_exceeded" => "The host is still working on this. Send again to check.",
        // Anything but a message: there is nothing to send again.
        STILL_APPLYING => "The host is still working on this. It may still apply.",
        // Claude did not answer, the host stopped before it recorded the delivery, or Claude took the message and the
        // host could not record it.
        "vendor.delivery_unknown" => {
            "Claude may have got your message. Check what the session did before you send it again, or it may be repeated."
        }
        // A Stop or a vault lock held the message back.
        "canceled" => "The message was stopped before it reached Claude. Your text is kept.",
        STOP_TOO_EARLY => "Nothing was stopped: the host could not take Stop yet. Press Stop again.",
        STOP_FAILED => "Stop was not carried out. Press it again if Claude is still working.",
        REQUEST_CANCELED => "The request was canceled. Try again.",
        "vendor.turn_not_active" => "No turn is running in this session any more. Send the message as a new turn.",
        "vendor.attachment_too_large" => "An attached file is too large to send. Attach a smaller one, then send again.",
        "frame_too_large" => "This message is too large to send. Attach fewer or smaller files, then send again.",
        "vendor.unsupported" => "This vendor does not support that action. Wait for the turn to end, then send again.",
        "vendor.command_unavailable" => "That action is not available for this session right now.",
        "vendor.unknown_command" => "The host did not recognise that action. Update Fugue and try again.",
        "vendor.session_not_found" => "This session no longer exists on the host. Start a new one.",
        "vendor.command_conflict" => "That action clashes with one already sent. Wait a moment, then send again.",
        "draft.busy" => "A send is already in progress.",
        "workspace.not_found" => "This workspace no longer exists. Open another one from the sidebar, then send again.",
        "workspace.config_invalid" => "This workspace's configuration is invalid. Fix it in Workspace settings, then send again.",
        "workspace.root_invalid" => "The folder to start in is not part of this workspace. Check its folders in Settings, then send again.",
        "workspace.root_missing" => "This workspace has no folder to start in. Add one in Settings, then send again.",
        "vendor.invalid_profile" => "The vendor rejected this draft's model or effort. Pick them again, then send again.",
        "vendor.invalid_mode" => "This permission mode is not allowed for the vendor. Pick another, then send again.",
        SEND_NOW_FAILED => "Claude was not asked to take it now. Your message still waits, until the next break in its work.",
        SEND_NOW_UNANSWERED => "The host did not answer. If Claude does not take your message now, it still waits for the next break.",
        PROMPT_TOO_LONG => "This message is too long to send. Shorten it, then send again.",
        _ => "The host refused this request. Check the settings, then try again.",
    }
}

impl ComposerState {
    /// The sentence of the failure shown. `typed` is what the input holds, when a view has reported it: after an edit,
    /// sending would not check on the earlier message but send another one.
    pub fn failure_line(&self, typed: Option<&str>) -> Option<&str> {
        let code = self.error()?;
        let key = self.key()?;
        // The host's own sentence says what does help, which the code alone cannot.
        let says = code == "vendor.session_state" || code == "vendor.attachment_too_large" || code == SEND_NOW_SAID;
        let said = self.said.as_ref().filter(|(k, _)| says && *k == key);
        if let Some((_, line)) = said {
            return Some(line);
        }
        let earlier = self.retry.as_ref().is_some_and(|r| r.key == key);
        let changed = typed.is_some_and(|typed| {
            let text = self.composed(&key, typed.trim_end(), &self.held_ids(&key));
            self.retry.as_ref().is_some_and(|r| r.text != text || r.files != self.held_ids(&key))
        });
        if code == "deadline_exceeded" && earlier && changed {
            return Some("The host is still working on the earlier message. Sending now would send another one.");
        }
        Some(failure_text(code))
    }
}

/// Not a host code: a Stop pressed during a Send that the host could not take yet.
pub(crate) const STOP_TOO_EARLY: &str = "stop.too_early";

/// Not a host code: a Stop the host answered with an error.
pub(crate) const STOP_FAILED: &str = "stop.failed";

/// Not a host code: `canceled` of a request that carries no message.
pub(crate) const REQUEST_CANCELED: &str = "request.canceled";

/// Not a host code: `deadline_exceeded` of a call that carries no message.
pub(crate) const STILL_APPLYING: &str = "deadline_exceeded.apply";

/// The code a failure of a call without a message is shown under.
pub(crate) fn without_message(code: &str) -> &str {
    match code {
        "deadline_exceeded" => STILL_APPLYING,
        "canceled" => REQUEST_CANCELED,
        _ => code,
    }
}

/// Not host codes: how a failure of Send now is shown. It sends nothing, so none of these asks to send again.
pub(crate) const SEND_NOW_SAID: &str = "send_now.said";
pub(crate) const SEND_NOW_FAILED: &str = "send_now.failed";
pub(crate) const SEND_NOW_UNANSWERED: &str = "send_now.unanswered";

/// Not a host code: the prompt is over `MAX_PROMPT_BYTES`, refused before a request is built.
pub const PROMPT_TOO_LONG: &str = "prompt.too_long";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composer_model::{Op, Target};
    use crate::composer_tests::{failure, open, open_draft, started};

    #[test]
    fn a_code_picks_a_fixed_sentence_and_an_unknown_one_blames_the_request() {
        assert!(failure_text("vault.locked").contains("vault is locked"));
        assert!(failure_text("unavailable").contains("not reachable"));
        assert!(failure_text("something.new").contains("refused this request"));
        assert!(failure_text(PROMPT_TOO_LONG).contains("too long"));
    }

    #[test]
    fn a_message_too_large_never_blames_the_settings() {
        for code in ["vendor.attachment_too_large", "frame_too_large"] {
            assert!(failure_text(code).contains("too large"), "{code}");
        }
    }

    #[test]
    fn a_timeout_says_the_host_is_still_working() {
        assert!(failure_text("deadline_exceeded").contains("still working"));
    }

    /// The sentence names the file and the limit; the fixed words for the code cannot.
    #[test]
    fn the_hosts_sentence_about_a_file_is_what_is_shown() {
        const SAID: &str = "\"a.png\" is too large";
        let refused = || failure("vendor.attachment_too_large");
        let mut c = open("ready", "");
        assert!(c.submit("hello", "id1").is_some());
        c.on_line("s1", SAID.into());
        c.on_written(Op::Send, "s1", Err(refused()));
        assert_eq!(c.failure_line(None), Some(SAID));
        // The first send of a new session: the sentence goes with the answer and moves with the text.
        let mut draft = open_draft(false);
        assert!(draft.submit("hello", "a").is_some());
        let mut first = started("new", "a", Err(refused()));
        first.said = Some(SAID.into());
        let Some(handoff) = draft.on_started("draft:w1", Ok(first)).handoff else { panic!("no handoff") };
        let mut own = ComposerState::default();
        own.adopt(handoff);
        own.show(Target::Session("new".into()), None, "");
        assert_eq!(own.failure_line(None), Some(SAID));
    }
}
