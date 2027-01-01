//! The session tokens, by hash only: the clear token is handed to the start that asked for it and
//! the host keeps its SHA-256. A token belongs to one run of one session. It works from the mint,
//! so that the bridge can attach while the vendor still starts, and until its [`TokenGrant`] is
//! dropped or revoked, the session is closed or the host stops. Nothing brings it back.

use std::hint::black_box;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;
use fugue_platform::redact::Secret;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::group::ToolGroups;
use super::run::RunLimits;

const TOKEN_BYTES: usize = 32;
const HEX: &[u8; 16] = b"0123456789abcdef";

type Hash = [u8; 32];

/// What a token opens: the Fugue tools of one run of one session in one role, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionBinding {
    run: u64,
    pub(crate) session_id: String,
    pub(crate) role: String,
    /// The workspace the start was for; what stands in until the session is recorded.
    pub(crate) workspace_id: String,
}

impl SessionBinding {
    /// `key` as a grant of this run alone: a later run of the session never matches it.
    pub(crate) fn scoped(&self, key: &str) -> String {
        format!("{key}/run-{}", self.run)
    }
}

struct Entry {
    binding: SessionBinding,
    hash: Hash,
    limits: Arc<RunLimits>,
    /// Never sent on: it goes with the entry, which is how [`SessionTokens::revocation`] tells.
    ends: watch::Sender<()>,
}

#[derive(Default)]
struct State {
    runs: u64,
    /// The host stops: no token works from here on.
    stopped: bool,
    entries: Vec<Entry>,
}

pub(crate) struct SessionTokens {
    random: Arc<dyn Random>,
    state: Mutex<State>,
    /// The tools that never ask. A start names them as pre-approved, so they are kept where the
    /// start gets its token.
    groups: ToolGroups,
}

/// The right of one run to its token, held by the start and then by the running session. A
/// failed start drops it, which discards the token.
pub(crate) struct TokenGrant {
    tokens: Arc<SessionTokens>,
    run: u64,
}

impl TokenGrant {
    pub(crate) fn revoke(&self) {
        self.tokens.state().entries.retain(|entry| entry.binding.run != self.run);
    }

    /// The user sent this run a message.
    pub(crate) fn user_spoke(&self) {
        if let Some(entry) = self.tokens.state().entries.iter().find(|entry| entry.binding.run == self.run) {
            entry.limits.user_spoke();
        }
    }

    /// Whether the binding came from the token of this grant.
    pub(crate) fn covers(&self, binding: &SessionBinding) -> bool {
        self.run == binding.run
    }
}

impl Drop for TokenGrant {
    fn drop(&mut self) {
        self.revoke();
    }
}

fn hash_of(token: &Secret<String>) -> Hash {
    Sha256::digest(token.reveal().as_bytes()).into()
}

/// Whether two hashes are equal, in a time that does not tell where they differ.
fn same(a: &Hash, b: &Hash) -> bool {
    let differ = a.iter().zip(b).fold(0u8, |differ, (a, b)| differ | (a ^ b));
    black_box(differ) == 0
}

impl SessionTokens {
    pub(crate) fn new(random: Arc<dyn Random>) -> Arc<Self> {
        Arc::new(Self { random, state: Mutex::default(), groups: ToolGroups::default() })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn groups(&self) -> &ToolGroups {
        &self.groups
    }

    /// The token of a new run of `session_id`. After [`Self::revoke_all`] it never works.
    pub(crate) fn mint(self: &Arc<Self>, session_id: &str, role: &str, workspace_id: &str) -> Result<(Secret<String>, TokenGrant), Error> {
        let mut raw = vec![0u8; TOKEN_BYTES];
        let filled = self.random.fill(&mut raw);
        // Moved, not copied: wiped on drop, also when the source failed half way.
        let raw = Secret::new(raw);
        filled.map_err(|_| Error::new(Code::Internal, "mint the session token"))?;
        // Its full size from the start: a string that grows leaves unwiped copies behind.
        let mut text = String::with_capacity(2 * TOKEN_BYTES);
        for byte in raw.reveal() {
            text.push(char::from(HEX[usize::from(byte >> 4)]));
            text.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
        let token = Secret::new(text);
        let hash = hash_of(&token);
        let mut state = self.state();
        state.runs += 1;
        let run = state.runs;
        if !state.stopped {
            let (session_id, role, workspace_id) = (session_id.to_owned(), role.to_owned(), workspace_id.to_owned());
            let binding = SessionBinding { run, session_id, role, workspace_id };
            state.entries.push(Entry { binding, hash, limits: Arc::default(), ends: watch::Sender::new(()) });
        }
        Ok((token, TokenGrant { tokens: Arc::clone(self), run }))
    }

    /// The binding of a presented token. Every hash is compared, a match or not.
    pub(crate) fn verify(&self, token: &Secret<String>) -> Option<SessionBinding> {
        let presented = hash_of(token);
        let state = self.state();
        let mut found = None;
        for entry in &state.entries {
            if same(&presented, &entry.hash) {
                found = Some(&entry.binding);
            }
        }
        found.cloned()
    }

    /// Closes once the token of the binding stops working; `None` when it does not work already.
    pub(crate) fn revocation(&self, binding: &SessionBinding) -> Option<watch::Receiver<()>> {
        self.state().entries.iter().find(|entry| entry.binding == *binding).map(|entry| entry.ends.subscribe())
    }

    /// What the run of the binding has going and what is closed to it.
    pub(crate) fn limits(&self, binding: &SessionBinding) -> Option<Arc<RunLimits>> {
        self.state().entries.iter().find(|entry| entry.binding == *binding).map(|entry| Arc::clone(&entry.limits))
    }

    /// Whether the token the binding came from still works.
    pub(crate) fn live(&self, binding: &SessionBinding) -> bool {
        self.state().entries.iter().any(|entry| entry.binding == *binding)
    }

    /// The run of `session_id` whose token still works, the newest where there are more.
    pub(crate) fn run_of(&self, session_id: &str) -> Option<u64> {
        let state = self.state();
        state.entries.iter().filter(|entry| entry.binding.session_id == session_id).map(|entry| entry.binding.run).max()
    }

    /// Ends the token of every run of `session_id`, also of one still starting.
    pub(crate) fn revoke_session(&self, session_id: &str) {
        self.state().entries.retain(|entry| entry.binding.session_id != session_id);
    }

    /// Ends every token, and every later one: the host stops.
    pub(crate) fn revoke_all(&self) {
        let mut state = self.state();
        state.stopped = true;
        state.entries.clear();
    }
}

#[cfg(test)]
#[path = "tests/tokens.rs"]
mod tests;
