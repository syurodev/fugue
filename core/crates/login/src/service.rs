//! The service: who may start, cancel and answer a login.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use fugue_platform::redact::Secret;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::code::{self, Dedup};
use crate::port::{LoginVendor, Started};
use crate::progress::{LoginState, Progress};
use crate::slot::{follow, Slot};

/// Who calls, from the connection's handshake.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    /// The principal the connection said it is.
    pub principal: &'a str,
    /// The TUI, the CLI, the app or its background process.
    pub local: bool,
}

/// The bounds of a login.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// How long a login may take.
    pub timeout: Duration,
    /// How long stopping its process may take.
    pub stop_limit: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(15 * 60), stop_limit: Duration::from_secs(12) }
    }
}

/// Receives each change of a login. The final states must not be dropped by it; `started` and
/// `waiting` may be replaced by a later one of the same vendor.
pub type Publish = Box<dyn Fn(&Progress) + Send + Sync>;

pub(crate) struct Shared {
    pub(crate) config: Config,
    publish: Publish,
    pub(crate) report: Box<dyn Fn(&Error) + Send + Sync>,
    pub(crate) shutdown: CancellationToken,
    running: Mutex<HashMap<String, Arc<Slot>>>,
    /// Held while a login ends and frees its slot, and while one first announces itself.
    order: Mutex<()>,
}

impl Shared {
    fn running(&self) -> MutexGuard<'_, HashMap<String, Arc<Slot>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn announce(&self, progress: &Progress) {
        (self.publish)(progress);
    }

    /// Keeps the outcome of one login ahead of everything about the next of its vendor: clients
    /// replace a login by its vendor. Taken before `running`, never after.
    pub(crate) fn ordered(&self) -> MutexGuard<'_, ()> {
        self.order.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn release(&self, slot: &Arc<Slot>) {
        let mut running = self.running();
        if running.get(&slot.vendor).is_some_and(|held| Arc::ptr_eq(held, slot)) {
            running.remove(&slot.vendor);
        }
        drop(running);
        slot.done.cancel();
    }
}

/// Frees the slot even when the task that holds it panics or is dropped.
struct Release(Arc<Shared>, Arc<Slot>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.release(&self.1);
    }
}

/// The logins of the host.
pub struct LoginService {
    shared: Arc<Shared>,
    /// Every known vendor, with its login when it has a command for one.
    vendors: HashMap<String, Option<Arc<dyn LoginVendor>>>,
    ids: Arc<dyn IdGenerator>,
    tasks: TaskTracker,
    codes: Arc<tokio::sync::Mutex<Dedup>>,
}

fn require_local(caller: Caller<'_>) -> Result<(), Error> {
    if !caller.local {
        return Err(Error::new(Code::PermissionDenied, "only local principals may use accounts"));
    }
    Ok(())
}

async fn submit(shared: &Shared, principal: &str, login_id: &str, pasted: &Secret<String>) -> Result<(), Error> {
    let slot = shared.running().values().find(|slot| slot.id == login_id).cloned();
    let slot = slot.ok_or_else(|| Error::new(Code::FailedPrecondition, "login is not running"))?;
    if slot.principal != principal {
        return Err(Error::new(Code::PermissionDenied, "login belongs to another principal"));
    }
    if !slot.accepts_code {
        return Err(Error::new(Code::FailedPrecondition, "vendor login does not accept a pasted code"));
    }
    let control = slot.held().control.clone();
    let control = control.ok_or_else(|| Error::new(Code::FailedPrecondition, "login process is not running"))?;
    // A CLI that does not read its stdin must not hold every later code.
    let written = tokio::time::timeout(shared.config.stop_limit, control.write_code(pasted)).await;
    let written = written.map_err(|e| Error::wrap(Code::DeadlineExceeded, "write login code to process", e))?;
    written.map_err(|e| match e.code() {
        Code::FailedPrecondition => Error::wrap(e.code(), "login process is no longer accepting input", e),
        code => Error::wrap(code, "write login code to process", e),
    })
}

impl LoginService {
    /// A service over `vendors`. `report` receives failures to stop a process; it gets no output
    /// of the CLI.
    pub fn new(
        config: Config,
        vendors: HashMap<String, Option<Arc<dyn LoginVendor>>>,
        ids: Arc<dyn IdGenerator>,
        publish: Publish,
        report: Box<dyn Fn(&Error) + Send + Sync>,
    ) -> Self {
        let shared =
            Shared { config, publish, report, shutdown: CancellationToken::new(), running: Mutex::default(), order: Mutex::default() };
        Self { shared: Arc::new(shared), vendors, ids, tasks: TaskTracker::new(), codes: Arc::default() }
    }

    /// Starts the vendor's login and returns its identity; it goes on after the call. Dropping the
    /// call before it answers stops the login.
    pub async fn start(&self, caller: Caller<'_>, vendor_name: &str) -> Result<String, Error> {
        require_local(caller)?;
        let known = self.vendors.get(vendor_name);
        let known = known.ok_or_else(|| Error::new(Code::VendorUnsupported, "the vendor is not supported yet"))?;
        let vendor = known.clone().ok_or_else(|| {
            let message = format!("{vendor_name} has no login command; sign in from the {vendor_name} app");
            Error::new(Code::FailedPrecondition, message)
        })?;
        // Before anything spawns, so that a failed allocation leaves no process.
        let id = self.ids.new_id().map_err(|e| Error::wrap(Code::Internal, "allocate a login identity", e))?;
        let slot = Arc::new(Slot {
            id: id.clone(),
            vendor: vendor_name.to_owned(),
            principal: caller.principal.to_owned(),
            accepts_code: vendor.accepts_code(),
            needs_terminal: vendor.needs_terminal(),
            cancel: CancellationToken::new(),
            done: CancellationToken::new(),
            held: Mutex::default(),
        });
        {
            let mut running = self.shared.running();
            if self.shared.shutdown.is_cancelled() {
                return Err(Error::new(Code::Unavailable, "the host is stopping"));
            }
            if let Some(current) = running.get(vendor_name) {
                let message = format!("a login is already running for {vendor_name} (login {})", current.id);
                return Err(Error::new(Code::AlreadyExists, message));
            }
            running.insert(vendor_name.to_owned(), Arc::clone(&slot));
        }
        let (answer, answered) = oneshot::channel();
        // A caller that goes away before it has the identity started a login nobody asked to
        // keep: it is stopped.
        let abandoned = slot.cancel.clone().drop_guard();
        let shared = Arc::clone(&self.shared);
        // The task owns the slot from here: a caller that goes away strands nothing.
        self.tasks.spawn(async move {
            let _release = Release(Arc::clone(&shared), Arc::clone(&slot));
            // Awaited also after a cancel or the shutdown: dropping it would leave what it
            // started to nobody.
            let stopping = shared.shutdown.child_token();
            let started = {
                let mut start = vendor.start(&stopping);
                tokio::select! {
                    started = &mut start => started,
                    () = slot.cancel.cancelled() => {
                        stopping.cancel();
                        start.await
                    }
                }
            };
            let started = started.map_err(|error| match shared.shutdown.is_cancelled() {
                true => Error::new(Code::Unavailable, "the host is stopping"),
                false => error,
            });
            match started {
                Ok(Started { lines, control }) => {
                    {
                        let _order = shared.ordered();
                        slot.held().control = Some(Arc::clone(&control));
                        shared.announce(&slot.progress(LoginState::Started));
                    }
                    let _ = answer.send(Ok(()));
                    follow(shared, slot, vendor, control, lines).await;
                }
                // Cancelled while it started: an outcome like any other, for who asked for the
                // login and who asked to end it.
                Err(_) if slot.cancel.is_cancelled() && !shared.shutdown.is_cancelled() => {
                    let _order = shared.ordered();
                    shared.release(&slot);
                    shared.announce(&slot.progress(LoginState::Cancelled));
                    let _ = answer.send(Ok(()));
                }
                Err(error) => {
                    shared.release(&slot);
                    let message = format!("start the {} login", slot.vendor);
                    let _ = answer.send(Err(Error::wrap(error.code(), message, error)));
                }
            }
        });
        let answered = answered.await.map_err(|e| Error::wrap(Code::Internal, "start the login", e))?;
        abandoned.disarm();
        answered.map(|()| id)
    }

    /// Stops the vendor's login and returns once it has ended.
    pub async fn cancel(&self, caller: Caller<'_>, vendor_name: &str) -> Result<(), Error> {
        require_local(caller)?;
        let slot = self.shared.running().get(vendor_name).cloned();
        let slot = slot.ok_or_else(|| Error::new(Code::NotFound, format!("no login is running for {vendor_name}")))?;
        slot.cancel.cancel();
        let ended = tokio::time::timeout(self.shared.config.stop_limit, slot.done.cancelled()).await;
        ended.map_err(|e| Error::wrap(Code::DeadlineExceeded, format!("stop the {vendor_name} login process"), e))
    }

    /// Passes one pasted code to the login that the same principal started.
    pub async fn submit_code(&self, caller: Caller<'_>, command_id: &str, login_id: &str, pasted: Secret<String>) -> Result<(), Error> {
        require_local(caller)?;
        if command_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "command_id is required"));
        }
        if command_id.len() > code::MAX_ID_BYTES {
            return Err(Error::new(Code::InvalidArgument, "command_id is too long"));
        }
        if login_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "login_id is required"));
        }
        if login_id.len() > code::MAX_ID_BYTES {
            return Err(Error::new(Code::InvalidArgument, "login_id is too long"));
        }
        code::validate(&pasted)?;
        let (shared, codes) = (Arc::clone(&self.shared), Arc::clone(&self.codes));
        let (command_id, login_id) = (command_id.to_owned(), login_id.to_owned());
        let principal = caller.principal.to_owned();
        // A task of its own: a written code is remembered even when its caller goes away. The
        // lock makes a repeat wait for the first and answer as it did.
        let work = self.tasks.spawn(async move {
            let mut codes = codes.lock().await;
            if let Some(answer) = codes.replay(&command_id, &principal, &login_id) {
                return answer;
            }
            let answer = submit(&shared, &principal, &login_id, &pasted).await;
            codes.remember(command_id, principal, login_id, &answer);
            answer
        });
        work.await.map_err(|e| Error::wrap(Code::Internal, "write login code to process", e))?
    }

    /// Whether a login of the vendor is under way, from its request until it has ended.
    pub fn under_way(&self, vendor_name: &str) -> bool {
        self.shared.running().contains_key(vendor_name)
    }

    /// The running logins, for the topic's snapshot.
    pub fn snapshot(&self) -> Result<Vec<u8>, Error> {
        #[derive(serde::Serialize)]
        struct Wire {
            logins: Vec<Progress>,
        }
        // One whose CLI is still being started has announced nothing, and may never.
        let mut logins: Vec<Progress> = self.shared.running().values().filter_map(|slot| slot.running()).collect();
        logins.sort_by(|a, b| a.vendor.cmp(&b.vendor));
        serde_json::to_vec(&Wire { logins }).map_err(|e| Error::wrap(Code::Internal, "marshal the login topic snapshot", e))
    }

    /// Stops every login, with no final event, and waits for their tasks.
    pub async fn close(&self) {
        self.shared.shutdown.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }
}
