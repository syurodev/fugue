//! What the composer says about a stopped session (FUG-558): the host's banner, what it offers (Resume, Close), the failure of
//! those two, and the choice a new session like this one starts with. A continuation of `composer_model.rs`; the writes are in
//! `composer_write.rs` and the tests in `composer_stopped_tests.rs`.

use fugue_hostlink::{Choice, ComposerCommand, SessionComposer, StoppedNotice, VendorKind};

use crate::composer_model::{ComposerState, Target};

impl ComposerState {
    /// The host's banner of a stopped session, only when the host says it needs one (a quiet stop has none).
    pub fn stopped_notice(&self) -> Option<&StoppedNotice> {
        self.host.as_ref().filter(|h| h.stopped).and_then(|h| h.notice.as_ref()).filter(|n| n.needs_banner)
    }

    /// The session is stopped and the host reads it as resumable: Resume is offered, in the banner and the slot header.
    pub fn resumable(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.stopped && h.session.resumable)
    }

    /// Resume would send now: resumable, and no write of this session waits for the host.
    pub fn can_resume(&self) -> bool {
        self.resumable() && !self.busy() && matches!(self.target, Target::Session(_))
    }

    /// Close is offered when the host says so (`closable`), never from the state string.
    pub fn closable(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.stopped && h.session.closable)
    }

    pub fn can_close(&self) -> bool {
        self.closable() && !self.busy() && matches!(self.target, Target::Session(_))
    }

    /// The choice a new session starts with to be like this one: its vendor, model, effort and root, in its workspace. `None`
    /// until the host has answered for a session whose vendor this client knows.
    pub fn same_again(&self) -> Option<Choice> {
        let info = self.info().filter(|i| !i.workspace_id.is_empty())?;
        let vendor = info.vendor.filter(|v| *v != VendorKind::Other)?;
        Some(Choice {
            vendor: Some(vendor),
            model: info.model.clone(),
            effort: info.effort.clone(),
            workspace_id: info.workspace_id.clone(),
            root_name: info.root_name.clone(),
            ..Choice::default()
        })
    }

    /// The failure of Resume or Close for the shown session: the host's code (which `failure_text` words) and, when the host sent
    /// one, its own sentence for it, which is shown as it is.
    pub fn banner_error(&self) -> Option<(&str, Option<&str>)> {
        let key = self.key()?;
        self.banner_error.as_ref().filter(|(k, ..)| *k == key).map(|(_, code, line)| (code.as_str(), line.as_deref()))
    }

    /// Closes the stopped banner's failure line; the composer's own stays (`dismiss_error`).
    pub fn dismiss_banner_error(&mut self) {
        self.banner_error = None;
    }

    /// The host's sentence for the refusal of a resume or close; it is kept for that write's failure, which follows.
    pub fn on_line(&mut self, session_id: &str, text: String) {
        self.pending_line = Some((session_id.to_owned(), text));
    }

    /// A Resume or Close failed: its failure is for the banner. The host's sentence, if it sent one for this session, goes with it.
    pub(crate) fn banner_failed(&mut self, key: &str, code: &str) {
        let line = self.pending_line.take().filter(|(k, _)| k == key).map(|(_, text)| text);
        self.banner_error = Some((key.to_owned(), code.to_owned(), line));
    }

    /// Resume was accepted: it stays pending until a state read shows the session no longer stopped, so a click between the
    /// answer and that read cannot send a second one.
    pub(crate) fn resume_accepted(&mut self, key: &str) {
        self.resuming.insert(key.to_owned(), RESUME_READS);
    }

    /// A state answer for `session_id`: a session that is not stopped any more is no longer resuming. The first answer may
    /// predate the accept, so a session that still reads stopped is let go after `RESUME_READS` answers rather than locked for good.
    pub(crate) fn note_resume_answer(&mut self, session_id: &str, answer: Option<&SessionComposer>) {
        let Some(left) = self.resuming.get_mut(session_id) else { return };
        *left = left.saturating_sub(1);
        if *left == 0 || answer.is_some_and(|host| !host.stopped) {
            self.resuming.remove(session_id);
        }
    }

    /// A draft is wanted with this choice picked. When it is shown already the choice applies now; otherwise it waits for its
    /// target (`show` gives it) and is dropped if another target is wanted first (`want_target`).
    pub fn seed_for(&mut self, target: &Target, choice: Choice) -> Vec<ComposerCommand> {
        if self.target == *target {
            self.picked = Some(choice);
            return self.read_draft();
        }
        self.pending_seed = Some((target.clone(), choice));
        Vec::new()
    }

    /// The target the app wants changed: a waiting choice for another target is forgotten.
    pub fn want_target(&mut self, target: &Target) {
        if self.pending_seed.as_ref().is_some_and(|(t, _)| t != target) {
            self.pending_seed = None;
        }
    }

    /// The reads of a waiting choice, once its target is shown; one for any other target is dropped.
    pub(crate) fn take_pending_seed(&mut self) -> Vec<ComposerCommand> {
        match self.pending_seed.take() {
            Some((target, choice)) if target == self.target => {
                self.picked = Some(choice);
                self.read_draft()
            }
            _ => Vec::new(),
        }
    }
}

/// How many state answers a resumed session may take before it is let go as still stopped.
const RESUME_READS: u8 = 2;
