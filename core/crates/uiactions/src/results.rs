//! What an agent's own tool made, kept for the app to show (UIA-25). The agent gets an id and no
//! data; the app reads the content through the module's own typed RPC. Nothing goes to disk.

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;

use crate::module::{Found, Load};
use crate::reply::{refused, Code as Refused, Refusal};
use crate::service::Service;
use crate::value::{Saved, Target};
use crate::{MAX_HOST_RESULT_BYTES, MAX_MODULE_RESULT_BYTES, MAX_SESSION_RESULTS};

/// The unlock and the run of a session that data was read under. [`Service::mark`] makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub(crate) unlock: u64,
    pub(crate) run: u64,
}

/// What a module hands over after its tool ran.
pub struct NewResult {
    /// [`Service::mark`], taken before you read the data: after a lock, or an end of the session,
    /// since then the result is refused, also when both are back.
    pub mark: Mark,
    pub session_id: String,
    pub workspace_id: String,
    /// The registered screen that shows it; its module owns the result.
    pub screen: &'static str,
    /// What the screen is opened on, as [`crate::Found::target`] gives it; may be empty.
    pub target: Target,
    /// The module's own message: the layer knows no type, and the size is exact.
    pub content: Vec<u8>,
}

/// No `Debug`: a content never reaches a log.
struct Kept {
    id: String,
    session_id: String,
    workspace_id: String,
    module: &'static str,
    screen: &'static str,
    target: Target,
    content: Arc<[u8]>,
}

/// The store. The host makes one for its [`Service`] and calls [`Results::forget`] when the vault
/// locks.
pub struct Results {
    random: Arc<dyn Random>,
    /// The oldest first.
    kept: Mutex<Vec<Kept>>,
}

impl Results {
    pub fn new(random: Arc<dyn Random>) -> Self {
        Self { random, kept: Mutex::default() }
    }

    /// Drops everything. It only takes a lock: a vault guard may call it.
    pub fn forget(&self) {
        self.kept().clear();
    }

    fn kept(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn end_session(&self, session_id: &str) {
        self.kept().retain(|kept| kept.session_id != session_id);
    }

    /// `present` answers the mark that holds now. It is asked under the lock of the store: a vault
    /// lock or an end of the session that comes after the answer waits for that lock and then drops
    /// what was added. So a race leaves nothing behind.
    pub(crate) fn put(&self, module: &'static str, new: NewResult, present: impl FnOnce() -> Option<Mark>) -> Result<String, Error> {
        if new.content.len() > MAX_MODULE_RESULT_BYTES {
            return Err(Error::new(Code::InvalidArgument, "the result is larger than a module may keep"));
        }
        // Random and not counted up: an id cannot be guessed from another one.
        let mut bytes = [0; 16];
        self.random.fill(&mut bytes).map_err(|err| Error::wrap(Code::Internal, "allocate a result id", err))?;
        let id = format!("{:032x}", u128::from_be_bytes(bytes));
        let NewResult { mark, session_id, workspace_id, screen, target, content } = new;
        // Copied here: every other call waits for the lock.
        let content: Arc<[u8]> = content.into();
        let mut kept = self.kept();
        if present() != Some(mark) {
            return Err(Error::new(Code::FailedPrecondition, "the vault was locked or the session ended since the data was read"));
        }
        kept.push(Kept { id: id.clone(), session_id, workspace_id, module, screen, target, content });
        trim(&mut kept);
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn is_locked(&self) -> bool {
        self.kept.try_lock().is_err()
    }

    /// The content, for the module's own call from the app.
    pub(crate) fn content(&self, module: &str, workspace_id: &str, id: &str) -> Option<Arc<[u8]>> {
        let kept = self.kept();
        let found = kept.iter().find(|kept| kept.id == id && kept.module == module && kept.workspace_id == workspace_id);
        found.map(|kept| Arc::clone(&kept.content))
    }

    /// The target to open the screen on, for the session that made the result.
    pub(crate) fn target(&self, session_id: &str, workspace_id: &str, screen: &str, id: &str) -> Option<Target> {
        let kept = self.kept();
        let found = kept
            .iter()
            .find(|kept| kept.id == id && kept.session_id == session_id && kept.workspace_id == workspace_id && kept.screen == screen);
        found.map(|kept| kept.target.clone())
    }
}

/// What one module holds: its bytes, and where its older results are, the oldest first.
#[derive(Default)]
struct Share {
    bytes: usize,
    older: VecDeque<usize>,
}

impl Share {
    /// The oldest of the module that is not dropped yet.
    fn oldest(&mut self, gone: &[bool]) -> Option<usize> {
        while self.older.front().is_some_and(|&at| gone[at]) {
            self.older.pop_front();
        }
        self.older.front().copied()
    }
}

/// Drops the oldest until every bound holds. The newest is the last one and is never dropped: it
/// is within each bound alone. One pass sums what is held and one removes what goes, so the work
/// under the lock grows with what is kept and not with its square.
fn trim(kept: &mut Vec<Kept>) {
    let Some((newest, older)) = kept.split_last() else { return };
    let mut shares: BTreeMap<&'static str, Share> = BTreeMap::new();
    // The older results of the same session and module, the oldest first.
    let mut own = VecDeque::new();
    for (at, result) in older.iter().enumerate() {
        let share = shares.entry(result.module).or_default();
        share.bytes += result.content.len();
        share.older.push_back(at);
        if result.module == newest.module && result.session_id == newest.session_id {
            own.push_back(at);
        }
    }
    let mut gone = vec![false; kept.len()];
    let share = shares.entry(newest.module).or_default();
    share.bytes += newest.content.len();
    // A session's count of one module.
    while own.len() >= MAX_SESSION_RESULTS {
        let Some(at) = own.pop_front() else { break };
        gone[at] = true;
        share.bytes -= older[at].content.len();
    }
    // A module's bytes: the session that asks for more gives up its own first.
    while share.bytes > MAX_MODULE_RESULT_BYTES {
        let Some(at) = own.pop_front().or_else(|| share.oldest(&gone)) else { break };
        gone[at] = true;
        share.bytes -= older[at].content.len();
    }
    // The host's bytes: the module that holds most gives up its oldest, so that a large one does
    // not push out a smaller one's. One exception, as the newest is never dropped: where the module
    // that holds most has nothing else, the next one gives up although it is smaller.
    let mut total: usize = shares.values().map(|share| share.bytes).sum();
    while total > MAX_HOST_RESULT_BYTES {
        let candidates = shares.values_mut().filter_map(|share| share.oldest(&gone).map(|at| (at, share)));
        let Some((at, share)) = candidates.max_by_key(|(at, share)| (share.bytes, Reverse(*at))) else { break };
        gone[at] = true;
        share.bytes -= older[at].content.len();
        total -= older[at].content.len();
    }
    let mut gone = gone.into_iter();
    kept.retain(|_| !gone.next().unwrap_or_default());
}

impl Service {
    /// What holds now for a session: take it before you read the data of a result and give it in
    /// [`NewResult::mark`]. `None` with the vault locked or the session ended: read nothing then.
    pub fn mark(&self, session_id: &str) -> Option<Mark> {
        Some(Mark { unlock: self.ports.unlock_mark()?, run: self.ports.session_run(session_id)? })
    }

    /// Keeps what a tool of the session made and answers its id. The oldest results make room. It
    /// is refused when its mark no longer holds, and past [`MAX_MODULE_RESULT_BYTES`]. Do not call
    /// it inside `Vault::with_unlocked`: it asks the vault itself.
    pub fn put_result(&self, new: NewResult) -> Result<String, Error> {
        let unfit = || Error::new(Code::Internal, "the result does not fit a registered screen");
        let (module, screen) = self.registry.screen(new.screen).ok_or_else(unfit)?;
        if screen.target_refusal(&new.target).is_some() {
            return Err(unfit());
        }
        let session = new.session_id.clone();
        self.results.put(module.id(), new, || self.mark(&session))
    }

    /// What an open by result id shows: the item kept with it. Nothing is read for it: the app
    /// reads the result and nothing else by itself. Never kept, dropped and another's are one answer.
    pub(crate) fn kept_item(&self, session_id: &str, workspace_id: &str, screen: &str, id: &str) -> Result<Found, Refusal> {
        let target = self.results.target(session_id, workspace_id, screen, id).ok_or_else(|| refused(Refused::UnknownResult))?;
        Ok(Found { target, saved: Saved::new(), load: Load::Auto })
    }

    /// The content of a result, for the module's own call from the app. `None` when it never
    /// existed, was dropped, or is not of this module and workspace.
    pub fn result(&self, module: &str, workspace_id: &str, result_id: &str) -> Option<Arc<[u8]>> {
        self.results.content(module, workspace_id, result_id)
    }

    /// The session ended: what was kept for it goes. What runs goes on.
    pub fn end_session(&self, session_id: &str) {
        self.results.end_session(session_id);
        self.requests.end_session(session_id);
    }
}
