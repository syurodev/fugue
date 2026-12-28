//! A vendor that does what a test tells it: the adapter, its session and its observations. No
//! process is started and no model is asked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_process::{Identity, Reason, StopProof, StopStatus};
use fugue_vendor_contract::{
    turn_not_running, AccountHome, Adapter, Admit, Capability, CloseReason, Controls, Decision, Events, ExitStatus, Input, LoginState,
    Model, Observation, PeerOwner, Probe, Session, SlashCommand, Spawning, StartSpec, TurnRef,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::{mpsc, Notify, Semaphore};
use tokio_util::sync::CancellationToken;

use super::fake_events::FakeEvents;
pub(super) use super::gate::Gate;

/// What the fake vendor was asked and how it behaves; one per adapter.
#[derive(Default)]
pub(super) struct Vendor {
    pub(super) script: Mutex<super::fake_events::Script>,
    pub(super) sent: Mutex<Vec<String>>,
    pub(super) specs: Mutex<Vec<StartSpec>>,
    pub(super) decisions: Mutex<Vec<(String, bool, bool)>>,
    /// The same answers, whole.
    pub(super) answers: Mutex<Vec<Decision>>,
    pub(super) interrupts: AtomicUsize,
    /// The reads of a session's directory so far.
    pub(super) directories: AtomicUsize,
    pub(super) interrupted: Notify,
    pub(super) resolved: Notify,
    /// Holds a start in its probe, before anything is spawned.
    pub(super) probe_gate: Gate,
    /// Holds a start at its spawn, before the process is registered.
    pub(super) spawn_gate: Gate,
    /// Holds a start after its process is registered.
    pub(super) start_gate: Gate,
    /// Holds a send after the vendor took the turn.
    pub(super) send_gate: Gate,
    /// The send fails with this text, as a vendor that quotes its wire output would.
    pub(super) send_error: Mutex<Option<String>>,
    /// The raw stderr the process left.
    pub(super) stderr: Mutex<Vec<u8>>,
    /// The observations of the newest session; dropping it ends the vendor's output.
    pub(super) output: Mutex<Option<mpsc::UnboundedSender<Observation>>>,
    /// Set once the host dropped its handle on the observations.
    pub(super) events_dropped: AtomicBool,
    /// The process id the next peer owner claims.
    pub(super) pid: Mutex<i32>,
    /// What a close proves, when it is not an empty tree.
    pub(super) close_proof: Mutex<Option<StopProof>>,
    /// Holds a close after the session stopped taking interrupts.
    pub(super) close_gate: Gate,
    /// The sessions closed so far.
    pub(super) closes: AtomicUsize,
    /// An interrupt fails as a vendor that does not stop.
    pub(super) interrupt_fails: AtomicBool,
    /// The next send panics.
    pub(super) send_panics: AtomicBool,
    /// The permission mode the sessions report.
    pub(super) mode: Mutex<String>,
    /// The next close panics.
    pub(super) close_panics: AtomicBool,
    /// The turns named so far.
    pub(super) turns: AtomicUsize,
    /// What was steered, as `turn:text`.
    pub(super) steered: Mutex<Vec<String>>,
    /// Holds a steer before the vendor answers it.
    pub(super) steer_gate: Gate,
    /// The next steer fails with this, before anything is recorded.
    pub(super) steer_refused: Mutex<Option<fn() -> Error>>,
    /// The adapter takes no image.
    pub(super) no_images: AtomicBool,
    /// A model listing fails, with a text that names a model.
    pub(super) listing_fails: AtomicBool,
    /// Holds a model listing before it is answered.
    pub(super) listing_gate: Gate,
    /// The control requests that reached the vendor.
    pub(super) controls: Mutex<Vec<String>>,
    /// Holds a control request before the vendor answers it.
    pub(super) control_gate: Gate,
    /// The next control request fails with this.
    pub(super) control_refused: Mutex<Option<fn() -> Error>>,
    /// Every control request fails with a text that quotes the vendor.
    pub(super) control_fails: AtomicBool,
    /// The vendor says no turn runs when asked to cancel the queued messages.
    pub(super) cancel_refused: AtomicBool,
    /// The error that the user's answers fail to be written with.
    pub(super) resolve_fails: Mutex<Option<fn() -> Error>>,
    /// Holds an answer before it is asked whether it may be written.
    pub(super) answer_gate: Gate,
    /// How often the models were listed.
    pub(super) listed: AtomicUsize,
    pub(super) models: Mutex<Vec<Model>>,
    pub(super) commands: Mutex<Vec<SlashCommand>>,
    /// The next read of a session's directory gets no answer in time.
    pub(super) directory_late: AtomicBool,
    pub(super) reads: super::spaces::Reads,
    /// The extra accounts the host configuration names, and whether they were opted into.
    pub(super) configured: Mutex<(bool, Vec<String>)>,
    /// What the status command says; unknown unless a test says otherwise.
    pub(super) login: Mutex<LoginState>,
    /// The home of each probe; empty for the machine's own login.
    pub(super) probed: Mutex<Vec<String>>,
    /// Holds a probe of a login before it is answered.
    pub(super) login_gate: Gate,
    /// The home of each model listing.
    pub(super) listed_homes: Mutex<Vec<String>>,
    /// A key or a helper signs the vendor in, or it does not say what does.
    pub(super) borrowed: AtomicBool,
    /// A probe of a login was told to stop.
    pub(super) probe_canceled: AtomicBool,
    /// The listing of one home, where it is not `models`.
    pub(super) models_of: Mutex<HashMap<String, Vec<Model>>>,
    /// The directory each probe of a session ran in.
    pub(super) probed_in: Mutex<Vec<PathBuf>>,
    /// A directory whose settings give the CLI a key.
    pub(super) key_in: Mutex<Option<PathBuf>>,
    /// How often the host read its account settings.
    pub(super) settings_reads: AtomicUsize,
    /// Holds a read of the account settings.
    pub(super) settings_gate: Gate,
    /// The status command of a sign-in errs.
    pub(super) probe_fails: AtomicBool,
    /// The next model listing panics.
    pub(super) listing_panics: AtomicBool,
    /// What the adapter settles only while a close stops the process.
    pub(super) at_close: Mutex<Vec<Observation>>,
    /// What the session was told of holding text.
    pub(super) holds: Mutex<Vec<bool>>,
    pub(super) hurry: super::fake_controls::Hurrying,
}

impl Vendor {
    pub(super) fn steered(&self) -> Vec<String> {
        self.steered.lock().unwrap().clone()
    }

    pub(super) fn controls(&self) -> Vec<String> {
        self.controls.lock().unwrap().clone()
    }

    /// One control request: recorded, held, then answered.
    pub(super) async fn control(&self, request: String) -> Result<(), Error> {
        self.controls.lock().unwrap().push(request);
        self.control_gate.pass().await;
        if let Some(error) = self.control_refused.lock().unwrap().take() {
            return Err(error());
        }
        if self.control_fails.load(Ordering::SeqCst) {
            return Err(Error::new(Code::VendorInvalidProfile, format!("the vendor wrote {}", super::SECRET)));
        }
        Ok(())
    }

    pub(super) fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

/// A process id no process has, under which the peer owner records a process that cannot be
/// confirmed gone.
pub(super) const UNREAPABLE: i32 = 2_147_483_600;

pub(super) struct FakeAdapter(pub(super) Arc<Vendor>);

struct Owner {
    pid: i32,
    /// The tree was read as empty.
    empty: Arc<AtomicBool>,
}

impl PeerOwner for Owner {
    fn identity(&self) -> Identity {
        // No process: nothing may ever be reaped or signalled for it.
        if self.pid == UNREAPABLE {
            // A scope that cannot be a unit of ours: a reap reads nothing and stays in doubt.
            let start_token = "00000000-0000-0000-0000-000000000000:1".to_owned();
            return Identity { pid: UNREAPABLE, start_token, scope_unit: "not a unit".to_owned() };
        }
        Identity { pid: 0, start_token: String::new(), scope_unit: String::new() }
    }

    fn owns_pid(&self, pid: i32) -> Result<bool, Error> {
        Ok(pid == self.pid && !self.empty.load(Ordering::SeqCst))
    }

    fn tree_empty(&self) -> Result<bool, Error> {
        Ok(self.empty.load(Ordering::SeqCst))
    }
}

impl Adapter for FakeAdapter {
    fn shutdown(&self, _kill_after: Duration) -> BoxFuture<'_, ()> {
        async {}.boxed()
    }

    fn capability(&self) -> Capability {
        let mut offered = fugue_claude::capability();
        offered.image_input &= !self.0.no_images.load(Ordering::SeqCst);
        offered
    }

    fn list_models<'a>(&'a self, home: &'a AccountHome) -> BoxFuture<'a, Result<Vec<Model>, Error>> {
        self.0.listed.fetch_add(1, Ordering::SeqCst);
        self.0.listed_homes.lock().unwrap().push(home.config_dir.clone());
        let failed = self.0.listing_fails.load(Ordering::SeqCst);
        async move {
            self.0.listing_gate.pass().await;
            assert!(!self.0.listing_panics.swap(false, Ordering::SeqCst), "a listing that panics");
            if failed {
                return Err(Error::new(Code::Internal, "the model secret-model-name is broken"));
            }
            let own = self.0.models_of.lock().unwrap().get(&home.config_dir).cloned();
            Ok(own.unwrap_or_else(|| self.0.models.lock().unwrap().clone()))
        }
        .boxed()
    }

    fn probe<'a>(&'a self, home: &'a AccountHome, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>> {
        self.0.probed.lock().unwrap().push(home.config_dir.clone());
        async move {
            tokio::select! {
                () = self.0.login_gate.pass() => {}
                () = cancel.cancelled() => {
                    self.0.probe_canceled.store(true, Ordering::SeqCst);
                    return Err(Error::new(Code::Canceled, "the probe was canceled"));
                }
            }
            if self.0.probe_fails.load(Ordering::SeqCst) {
                return Err(Error::new(Code::Internal, "the status command failed"));
            }
            let login = *self.0.login.lock().unwrap();
            let own_sign_in = login == LoginState::LoggedIn && !self.0.borrowed.load(Ordering::SeqCst);
            Ok(Probe { capability: fugue_claude::capability(), login, own_sign_in, ..Probe::default() })
        }
        .boxed()
    }

    fn probe_in<'a>(&'a self, home: &'a AccountHome, dir: &'a Path, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>> {
        self.0.probed_in.lock().unwrap().push(dir.to_owned());
        let keyed = self.0.key_in.lock().unwrap().as_deref() == Some(dir);
        let probed = self.probe(home, cancel);
        async move { probed.await.map(|probe| Probe { own_sign_in: probe.own_sign_in && !keyed, ..probe }) }.boxed()
    }

    fn start<'a>(&'a self, spec: &'a StartSpec, spawning: Spawning) -> BoxFuture<'a, Result<Box<dyn Session>, Error>> {
        async move {
            let vendor = Arc::clone(&self.0);
            vendor.specs.lock().unwrap().push(spec.clone());
            vendor.probe_gate.pass().await;
            let spawned = spawning();
            vendor.spawn_gate.pass().await;
            let empty = Arc::new(AtomicBool::new(false));
            let owner = Arc::new(Owner { pid: *vendor.pid.lock().unwrap(), empty });
            spawned(Arc::clone(&owner) as Arc<dyn PeerOwner>);
            vendor.start_gate.pass().await;
            let (output, receiver) = mpsc::unbounded_channel();
            *vendor.output.lock().unwrap() = Some(output);
            vendor.events_dropped.store(false, Ordering::SeqCst);
            let events = FakeEvents { receiver, vendor: Arc::clone(&vendor), partial: None };
            let session = FakeSession {
                vendor,
                owner,
                closing: AtomicBool::new(false),
                running: Mutex::default(),
                events: Mutex::new(Some(events)),
                // Closed by `close`, so that a held send ends with the process.
                gone: Semaphore::new(0),
            };
            Ok(Box::new(session) as Box<dyn Session>)
        }
        .boxed()
    }
}

pub(super) struct FakeSession {
    pub(super) vendor: Arc<Vendor>,
    owner: Arc<Owner>,
    closing: AtomicBool,
    running: Mutex<Option<String>>,
    events: Mutex<Option<FakeEvents>>,
    gone: Semaphore,
}

impl Session for FakeSession {
    fn running_turn(&self) -> Option<TurnRef> {
        self.running.lock().unwrap().clone().map(|id| TurnRef { id })
    }

    fn permission_mode(&self) -> String {
        self.vendor.mode.lock().unwrap().clone()
    }

    fn slash_commands(&self) -> Vec<SlashCommand> {
        self.vendor.commands.lock().unwrap().clone()
    }

    fn hold_text(&self, hold: bool) {
        self.vendor.holds.lock().unwrap().push(hold);
    }

    fn exit_status(&self) -> ExitStatus {
        ExitStatus { code: Some(7), stderr_tail: Secret::new(self.vendor.stderr.lock().unwrap().clone()) }
    }

    fn send(&self, input: Input) -> BoxFuture<'_, Result<TurnRef, Error>> {
        async move {
            self.vendor.sent.lock().unwrap().push(input.text);
            assert!(!self.vendor.send_panics.swap(false, Ordering::SeqCst), "a send that panics");
            if let Some(text) = self.vendor.send_error.lock().unwrap().clone() {
                return Err(Error::new(Code::Internal, text));
            }
            let id = format!("turn-{}", self.vendor.turns.fetch_add(1, Ordering::SeqCst) + 1);
            *self.running.lock().unwrap() = Some(id.clone());
            tokio::select! {
                () = self.vendor.send_gate.pass() => Ok(TurnRef { id }),
                _ = self.gone.acquire() => Err(fugue_vendor_contract::session_closed()),
            }
        }
        .boxed()
    }

    fn interrupt<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<(), Error>> {
        async move {
            self.vendor.interrupts.fetch_add(1, Ordering::SeqCst);
            self.vendor.interrupted.notify_one();
            if self.closing.load(Ordering::SeqCst) {
                Err(fugue_vendor_contract::session_closed())
            } else if self.vendor.interrupt_fails.load(Ordering::SeqCst) {
                Err(Error::new(Code::Internal, "the vendor did not stop"))
            } else if self.running.lock().unwrap().as_ref() == Some(&turn.id) {
                Ok(())
            } else {
                Err(turn_not_running())
            }
        }
        .boxed()
    }

    fn steer<'a>(&'a self, turn: &'a TurnRef, input: Input) -> BoxFuture<'a, Result<String, Error>> {
        async move {
            let refused = self.vendor.steer_refused.lock().unwrap().take();
            if let Some(refused) = refused {
                return Err(refused());
            }
            // Names each message by its number, as `steer-1`.
            let token = {
                let mut steered = self.vendor.steered.lock().unwrap();
                steered.push(format!("{}:{}", turn.id, input.text));
                format!("steer-{}", steered.len())
            };
            tokio::select! {
                () = self.vendor.steer_gate.pass() => Ok(token),
                _ = self.gone.acquire() => Err(fugue_vendor_contract::session_closed()),
            }
        }
        .boxed()
    }

    fn controls(&self) -> Option<&dyn Controls> {
        Some(self)
    }

    fn resolve<'a>(&'a self, request_id: &'a str, decision: Decision, admit: Admit) -> BoxFuture<'a, Result<(), Error>> {
        self.answer(request_id, decision, admit)
    }

    fn close(&self, _reason: CloseReason) -> BoxFuture<'_, Result<StopProof, Error>> {
        async move {
            self.closing.store(true, Ordering::SeqCst);
            assert!(!self.vendor.close_panics.swap(false, Ordering::SeqCst), "a close that panics");
            self.vendor.close_gate.pass().await;
            self.gone.close();
            std::mem::take(&mut *self.vendor.at_close.lock().unwrap()).into_iter().for_each(|said| self.vendor.emit(said));
            self.vendor.output.lock().unwrap().take();
            let proof =
                self.vendor.close_proof.lock().unwrap().unwrap_or(StopProof { status: StopStatus::Proved, reason: Reason::CgroupEmpty });
            self.owner.empty.store(proof.status == StopStatus::Proved, Ordering::SeqCst);
            self.vendor.closes.fetch_add(1, Ordering::SeqCst);
            Ok(proof)
        }
        .boxed()
    }

    fn peer_owner(&self) -> Arc<dyn PeerOwner> {
        Arc::clone(&self.owner) as Arc<dyn PeerOwner>
    }

    fn take_events(&self) -> Option<Box<dyn Events>> {
        self.events.lock().unwrap().take().map(|events| Box::new(events) as Box<dyn Events>)
    }
}
