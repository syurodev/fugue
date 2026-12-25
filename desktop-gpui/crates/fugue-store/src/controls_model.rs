//! The state of a session's controls (FUG-581): context usage, MCP servers and the sign-in to one of them. Plain Rust: it
//! says which commands to send and takes their answers. Nothing is polled. A read happens only when a view asks for what
//! it draws (`ensure`) or the user opens or refreshes a panel; a failed read is not repeated until the user does
//! something. An answer is matched by a ticket no other store holds, so a late or foreign one is dropped.

use fugue_hostlink::{CallbackUrl, ContextUsage, ControlFailure, ControlsCommand, ControlsUpdate, McpServer, McpState, SessionInfo};

use crate::composer_words::{failure_text, without_message};
use crate::login_urls::safe_https_target;
use crate::requester::next_token;

/// The vendor has no such thing: never asked again for this session, nothing shown.
const UNSUPPORTED: &str = "vendor.unsupported";
/// Nothing to show now, not an error: the session cannot answer, or the vault is locked.
const HIDDEN: [&str; 3] = ["vendor.session_state", "vendor.session_not_found", "vendor.vault_locked"];
/// The session states with a vendor process that can answer.
const LIVE: [&str; 4] = ["ready", "running", "awaiting_approval", "waiting"];
const RUNNING: [&str; 2] = ["running", "awaiting_approval"];

/// One thing read from the host.
#[derive(Debug)]
struct Slot<T> {
    value: Option<T>,
    waiting: Option<u64>,
    failure: Option<ControlFailure>,
    unsupported: bool,
    stale: bool,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { value: None, waiting: None, failure: None, unsupported: false, stale: false }
    }
}

impl<T> Slot<T> {
    fn wants(&self) -> bool {
        !self.unsupported && self.waiting.is_none() && (self.stale || (self.value.is_none() && self.failure.is_none()))
    }

    fn start(&mut self) -> u64 {
        let ticket = next_token();
        self.waiting = Some(ticket);
        self.stale = false;
        ticket
    }

    /// The user did something that makes another read right.
    fn again(&mut self) {
        self.stale = true;
    }

    fn answer(&mut self, ticket: u64, result: Result<T, ControlFailure>) -> bool {
        if self.waiting != Some(ticket) {
            return false;
        }
        self.waiting = None;
        match result {
            Ok(value) => {
                self.value = Some(value);
                self.failure = None;
            }
            Err(failure) => {
                if failure.code == UNSUPPORTED {
                    self.unsupported = true;
                }
                if self.unsupported || HIDDEN.contains(&failure.code.as_str()) {
                    self.value = None;
                }
                self.failure = Some(failure);
            }
        }
        true
    }

    fn view(&self) -> Reading<'_, T> {
        let failure = self.failure.as_ref().filter(|f| f.code != UNSUPPORTED && !HIDDEN.contains(&f.code.as_str()));
        Reading { value: self.value.as_ref(), error: failure.map(words), loading: self.waiting.is_some() }
    }
}

fn words(failure: &ControlFailure) -> String {
    failure.message.clone().unwrap_or_else(|| failure_text(without_message(&failure.code)).to_owned())
}

/// What a view draws of one read. Nothing at all while `!shown()`.
pub struct Reading<'a, T> {
    pub value: Option<&'a T>,
    /// Why the last read failed, when the user can act on it.
    pub error: Option<String>,
    pub loading: bool,
}

impl<T> Reading<'_, T> {
    pub fn shown(&self) -> bool {
        self.value.is_some() || self.error.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum McpWrite {
    Reconnect,
    Toggle,
    SignIn,
    Callback,
}

/// The sign-in to one server, while it is under way.
pub struct SignIn {
    pub server: String,
    /// The checked address and the host it goes to; `Err` with the reason when it may not be opened. `None` when the
    /// server gave no address, which is not a refusal.
    pub link: Option<Result<SignInLink, &'static str>>,
    pub callback_expected: bool,
}

pub struct SignInLink {
    pub url: String,
    pub host: String,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").field("server", &self.server).field("callback_expected", &self.callback_expected).finish_non_exhaustive()
    }
}

fn link_of(raw: &str) -> Result<SignInLink, &'static str> {
    let url = safe_https_target(raw)?;
    // The parser writes a non-ASCII host in its `xn--` form, so a look-alike name is seen for what it is.
    let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
    Ok(SignInLink { url, host })
}

#[derive(Debug)]
struct Write {
    ticket: u64,
    server: String,
    op: McpWrite,
}

#[derive(Debug, Default)]
pub struct Controls {
    session_id: String,
    live: bool,
    running: bool,
    model: String,
    usage: Slot<ContextUsage>,
    mcp: Slot<Vec<McpServer>>,
    write: Option<Write>,
    notice: Option<String>,
    sign_in: Option<SignIn>,
    locked: bool,
}

impl Controls {
    /// The session the composer shows now, with the host's latest facts about it.
    pub(crate) fn observe(&mut self, session_id: &str, info: Option<&SessionInfo>) {
        if self.session_id != session_id {
            *self = Self { session_id: session_id.to_owned(), locked: self.locked, ..Self::default() };
        }
        let Some(info) = info else { return };
        if !LIVE.contains(&info.state.as_str()) {
            // A stopped session has no vendor process: what was read of it is gone.
            let (session_id, locked) = (std::mem::take(&mut self.session_id), self.locked);
            *self = Self { session_id, locked, model: info.model.clone(), ..Self::default() };
            return;
        }
        let running = RUNNING.contains(&info.state.as_str());
        let turn_ended = self.running && !running;
        let model_changed = !self.model.is_empty() && self.model != info.model;
        self.live = true;
        self.running = running;
        self.model = info.model.clone();
        if turn_ended || model_changed {
            self.usage.again();
        }
        // A server still connecting would say so until the user opened the panel.
        let connecting = self.mcp.value.as_ref().is_some_and(|list| list.iter().any(|s| s.state == McpState::Connecting));
        if turn_ended && (self.mcp.failure.is_some() || connecting) {
            self.mcp.again();
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// True when `ensure` would ask for something.
    pub fn wants(&self) -> bool {
        self.live && !self.locked && (self.usage.wants() || self.mcp.wants())
    }

    /// The reads for what is on screen and not yet known.
    pub(crate) fn ensure(&mut self) -> Vec<ControlsCommand> {
        if !self.wants() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if self.usage.wants() {
            out.push(ControlsCommand::ReadUsage { ticket: self.usage.start(), session_id: self.session_id.clone() });
        }
        if self.mcp.wants() {
            out.push(ControlsCommand::ReadMcp { ticket: self.mcp.start(), session_id: self.session_id.clone() });
        }
        out
    }

    pub(crate) fn refresh_usage(&mut self) -> Vec<ControlsCommand> {
        self.usage.again();
        self.ensure()
    }

    pub(crate) fn refresh_mcp(&mut self) -> Vec<ControlsCommand> {
        if self.write.is_none() {
            self.notice = None;
        }
        self.mcp.again();
        self.ensure()
    }

    pub fn usage(&self) -> Reading<'_, ContextUsage> {
        self.usage.view()
    }

    pub fn mcp(&self) -> Reading<'_, Vec<McpServer>> {
        self.mcp.view()
    }

    /// The server a write is under way for, and which write.
    pub fn busy(&self) -> Option<(&str, McpWrite)> {
        self.write.as_ref().map(|w| (w.server.as_str(), w.op))
    }

    /// The host's refusal of the last write.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn sign_in(&self) -> Option<&SignIn> {
        self.sign_in.as_ref()
    }

    /// Starts a write when the session is live, nothing else is being written and the server is in the list.
    fn begin(&mut self, server: &str, op: McpWrite) -> Option<(u64, String)> {
        let listed = !server.is_empty() && self.mcp.value.as_ref().is_some_and(|list| list.iter().any(|s| s.name == server));
        if !self.live || self.write.is_some() || !listed {
            return None;
        }
        let ticket = next_token();
        self.write = Some(Write { ticket, server: server.to_owned(), op });
        self.notice = None;
        Some((ticket, self.session_id.clone()))
    }

    pub(crate) fn reconnect(&mut self, server: &str, command_id: String) -> Option<ControlsCommand> {
        let (ticket, session_id) = self.begin(server, McpWrite::Reconnect)?;
        Some(ControlsCommand::Reconnect { ticket, session_id, command_id, name: server.to_owned() })
    }

    pub(crate) fn toggle(&mut self, server: &str, enabled: bool, command_id: String) -> Option<ControlsCommand> {
        let (ticket, session_id) = self.begin(server, McpWrite::Toggle)?;
        Some(ControlsCommand::Toggle { ticket, session_id, command_id, name: server.to_owned(), enabled })
    }

    pub(crate) fn authenticate(&mut self, server: &str, command_id: String) -> Option<ControlsCommand> {
        let (ticket, session_id) = self.begin(server, McpWrite::SignIn)?;
        self.sign_in = None;
        Some(ControlsCommand::Authenticate { ticket, session_id, command_id, name: server.to_owned() })
    }

    /// Sends the pasted address to the server whose sign-in is under way. It is dropped, and wiped, when it cannot go.
    pub(crate) fn submit_callback(&mut self, url: CallbackUrl, command_id: String) -> Option<ControlsCommand> {
        let server = self.sign_in.as_ref().filter(|s| s.callback_expected)?.server.clone();
        if !url.is_valid() {
            self.notice = Some("That address is empty, too long or has control characters.".into());
            return None;
        }
        let (ticket, session_id) = self.begin(&server, McpWrite::Callback)?;
        Some(ControlsCommand::SubmitCallback { ticket, session_id, command_id, name: server, url })
    }

    /// The user goes back to the list. A sign-in finished in the browser alone tells the host and not this client,
    /// so the servers are read again.
    pub(crate) fn leave_sign_in(&mut self) -> Vec<ControlsCommand> {
        if self.sign_in.as_ref().is_none_or(|s| s.callback_expected) {
            return Vec::new();
        }
        self.mcp.again();
        self.ensure()
    }

    pub(crate) fn cancel_sign_in(&mut self) {
        self.sign_in = None;
        self.notice = None;
    }

    /// Takes an answer. The commands returned read again what a write changed.
    pub(crate) fn apply(&mut self, update: ControlsUpdate) -> Vec<ControlsCommand> {
        if update.session_id() != self.session_id {
            return Vec::new();
        }
        match update {
            ControlsUpdate::Usage { ticket, result, .. } => {
                self.usage.answer(ticket, result.map(|usage| *usage));
            }
            ControlsUpdate::Mcp { ticket, result, .. } => {
                if self.mcp.answer(ticket, result) {
                    self.close_finished_sign_in();
                }
            }
            ControlsUpdate::Written { ticket, result, .. } => {
                let Some(write) = self.write.take_if(|w| w.ticket == ticket) else { return Vec::new() };
                match result {
                    Ok(()) if write.op == McpWrite::Callback => self.sign_in = None,
                    Ok(()) => {}
                    Err(failure) => self.notice = Some(words(&failure)),
                }
                return self.read_mcp_after_write();
            }
            ControlsUpdate::Auth { ticket, result, .. } => {
                let Some(write) = self.write.take_if(|w| w.ticket == ticket) else { return Vec::new() };
                match result {
                    Ok(auth) => {
                        self.sign_in = Some(SignIn {
                            server: write.server,
                            link: (!auth.url.is_empty()).then(|| link_of(&auth.url)),
                            callback_expected: auth.callback_expected,
                        });
                    }
                    Err(failure) => self.notice = Some(words(&failure)),
                }
            }
        }
        Vec::new()
    }

    /// A read already on its way may have been answered before the write took effect: it is replaced.
    fn read_mcp_after_write(&mut self) -> Vec<ControlsCommand> {
        if !self.live {
            return Vec::new();
        }
        vec![ControlsCommand::ReadMcp { ticket: self.mcp.start(), session_id: self.session_id.clone() }]
    }

    fn close_finished_sign_in(&mut self) {
        let connected = |server: &str| {
            self.mcp.value.as_ref().is_some_and(|list| list.iter().any(|s| s.name == server && s.state == McpState::Connected))
        };
        if self.sign_in.as_ref().is_some_and(|s| connected(&s.server)) {
            self.sign_in = None;
        }
    }

    /// The link came back, or the vault opened or closed: forget everything read, keep which session this is.
    pub(crate) fn forget(&mut self) {
        let (session_id, live, running, locked) = (std::mem::take(&mut self.session_id), self.live, self.running, self.locked);
        *self = Self { session_id, live, running, locked, model: std::mem::take(&mut self.model), ..Self::default() };
    }

    /// The vault's state, told on every vault update. Locking wipes what was read and the sign-in; an unlock makes
    /// what was refused for a locked vault worth asking again.
    pub(crate) fn locked(&self) -> bool {
        self.locked
    }

    pub(crate) fn vault(&mut self, locked: bool) {
        let refused = |f: &Option<ControlFailure>| f.as_ref().is_some_and(|f| f.code == "vendor.vault_locked");
        let again = if locked { !self.locked } else { self.locked || refused(&self.usage.failure) || refused(&self.mcp.failure) };
        self.locked = locked;
        if again {
            self.forget();
        }
    }
}

/// True when the first word of the prompt is `/` and one of the vendor's multi-run commands.
pub fn quota_heavy<S: AsRef<str>>(prompt: &str, commands: &[S]) -> bool {
    let Some(rest) = prompt.trim_start().strip_prefix('/') else { return false };
    let word = rest.split(char::is_whitespace).next().unwrap_or_default();
    !word.is_empty() && commands.iter().any(|c| c.as_ref() == word)
}
