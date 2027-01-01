//! The actor of one running session: the one writer of its journal. It takes commands, the
//! vendor's observations, vault changes and stop results one at a time. The port of
//! `vendor_session_actor.go`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{Content, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{transition, Activity, Events, Fact, FactKind, SessionState, SlashCommand, State, WaitingReason};
use fugue_vendorstore::{Event, Session as Record};
use futures::FutureExt;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::deliver::SNAPSHOT_CAP;
use super::failure::{public, Failed};
use super::live::{Command, Live, Reply, Signal};
use super::recover::Recorded;
use super::VendorSessions;
use crate::config::LogLevel;

pub(super) const TURN_ENDED: &str = "VendorTurnEnded";
pub(super) const STATE_CHANGED: &str = "VendorSessionStateChanged";
pub(super) const SESSION_CLOSED: &str = "VendorSessionClosed";
/// The crash hook of the recovery tests, as in the Go host.
const CRASH_TURN_ACTIVE: &str = "vendor_turn_active";
const CRASH_EXIT_CODE: i32 = 137;

const LEFTOVER_NOTICE: &str = "resume_leftover";
const LEFTOVER_TEXT: &str = "The previous vendor process ended, but the host could not confirm that everything it started has ended. \
     A background command of the previous run may still be working.";

/// A failure that ends the actor: a write it could not make, or a vendor that never answered a
/// delivery. It carries fixed words and a code only, so it can be logged.
#[derive(Debug, Clone)]
pub(super) struct Fault {
    pub(super) op: &'static str,
    pub(super) kind: String,
    pub(super) code: Code,
    pub(super) silent: bool,
    /// The vendor had taken a message that is then not recorded.
    handed: bool,
}

impl Fault {
    pub(super) fn new(op: &'static str, code: Code) -> Self {
        Self { op, kind: String::new(), code, silent: false, handed: false }
    }

    pub(super) fn write(op: &'static str, kind: &str, err: &Error) -> Self {
        Self { kind: kind.to_owned(), ..Self::new(op, err.code()) }
    }

    pub(super) fn silent() -> Self {
        Self { silent: true, ..Self::new("deliver", Code::VendorDeliveryUnknown) }
    }

    /// The same failure after the vendor took a message.
    pub(super) fn handed(self) -> Self {
        Self { handed: true, ..self }
    }

    /// What the caller of the command that failed is told.
    pub(super) fn answer(&self) -> Failed {
        if self.silent {
            return super::failure::delivery_unknown();
        }
        if self.handed {
            return super::failure::unrecorded();
        }
        public(&Error::new(self.code, "vendor session operation failed"))
    }
}

pub(super) struct Actor {
    pub(super) host: Arc<VendorSessions>,
    pub(super) live: Arc<Live>,
    pub(super) info: Record,
    pub(super) state: State,
    pub(super) sequence: i64,
    /// No tool call and no waiting message at or before this sequence is left not ended: zero until
    /// a resume settled what earlier runs left.
    pub(super) settled: i64,
    pub(super) cwd: PathBuf,
    /// The turns the store holds open.
    pub(super) turns: BTreeSet<String>,
    /// Vendor-origin turns that ended: a late item is stored under the closed row, which the store would refuse to open again.
    pub(super) closed_turns: HashSet<String>,
    /// The turn baseline of each open turn.
    pub(super) baselines: HashMap<String, Option<String>>,
    /// Set when the session ends with turns open: their end snapshots share this one deadline.
    pub(super) ends_by: Option<Instant>,
    /// The list the vendor reported last; `None` until it reported one.
    pub(super) slash_commands: Option<Vec<SlashCommand>>,
    pub(super) waiting: super::waiting::Waiting,
    /// What the clients were last told of the vendor's offer to take a waiting message at once.
    pub(super) send_now_offered: bool,
    /// The title last written and one that waits for an unlocked vault; memory only.
    pub(super) title: String,
    pub(super) pending_title: String,
    /// The turn and the row of the message sent last, which the vendor may still drop.
    pub(super) sent_row: Option<(String, String)>,
    /// The turn a vault lock asked the vendor to stop.
    pub(super) vault_interrupt: Option<String>,
    /// The vault revision the session was last told about.
    pub(super) vault_seen: Option<u64>,
    pub(super) activity: Activity,
    /// The vendor refused the sign-in since the last turn ended.
    pub(super) sign_in_refused: bool,
    /// Set once the session row is written: nothing of the vendor is read before.
    pub(super) attached: bool,
    pub(super) finished: bool,
    /// What is written from here on is no activity of the session.
    pub(super) quiet: bool,
    pub(super) stop_proved: bool,
}

impl Actor {
    pub(super) fn new(host: Arc<VendorSessions>, live: Arc<Live>, info: Record, cwd: PathBuf) -> Self {
        let state = State {
            kind: SessionState::parse(&info.state).unwrap_or(SessionState::Starting),
            reason: WaitingReason::parse(&info.waiting_reason),
        };
        let sequence = info.last_sequence.max(1);
        Self {
            host,
            live,
            info,
            state,
            sequence,
            settled: 0,
            cwd,
            turns: BTreeSet::new(),
            closed_turns: HashSet::new(),
            baselines: HashMap::new(),
            ends_by: None,
            slash_commands: None,
            waiting: Default::default(),
            send_now_offered: false,
            title: String::new(),
            pending_title: String::new(),
            vault_interrupt: None,
            sent_row: None,
            vault_seen: None,
            activity: Activity::default(),
            sign_in_refused: false,
            attached: false,
            finished: false,
            quiet: false,
            stop_proved: false,
        }
    }

    /// Runs the session to its end and then leaves the registry, also when the run panicked: the
    /// process is stopped, the failure recorded, and the queued commands dropped, which answers
    /// their callers.
    pub(super) async fn supervised(mut self, commands: mpsc::Receiver<Command>, signals: mpsc::Receiver<Signal>, events: Box<dyn Events>) {
        if AssertUnwindSafe(self.run(commands, signals, events)).catch_unwind().await.is_err() {
            let fault = Fault::new("panic", Code::Internal);
            // A panic in the recording too must not keep the entry and its slot.
            if AssertUnwindSafe(self.fail(fault)).catch_unwind().await.is_err() {
                self.log(LogLevel::Error, "the failure of a vendor session actor was not recorded");
            }
        }
        self.retire().await;
    }

    /// Runs until the session ended. Dropping `events` would stop the session, so it is held for as long.
    async fn run(&mut self, mut commands: mpsc::Receiver<Command>, mut signals: mpsc::Receiver<Signal>, mut events: Box<dyn Events>) {
        let mut vault = self.host.vault.observe();
        let (mut ended, mut observed) = (false, true);
        while !self.finished {
            // Before anything else is read: the vault may have locked and opened during the last step.
            if self.attached {
                self.follow_vault(&mut events);
            }
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    self.command(command).await;
                }
                Some(signal) = signals.recv() => {
                    if self.attached && !ended {
                        ended = Box::pin(self.drain_before(&signal, &mut events)).await;
                    }
                    let handled = self.signal(signal).await;
                    self.or_fail(handled).await;
                }
                observation = events.next(), if self.attached && !ended => ended = self.take(observation, &mut events).await,
                alive = vault.changed(), if self.attached && observed => {
                    observed = alive;
                    self.follow_vault(&mut events);
                    let handled = self.vault_changed().await;
                    self.or_fail(handled).await;
                }
            }
        }
    }

    /// Leaves the registry. What a stop could not prove is checked and remembered first, so that
    /// whoever waited for this session finds it.
    async fn retire(self) {
        // The token first, then what waits for an answer, both before the reap, which takes time.
        self.live.revoke_token();
        self.host.relay.end_session(&self.info.id);
        if let Some(ended) = self.host.on_end.get() {
            ended(&self.info.id);
        }
        let owner = self.live.session.peer_owner();
        if !self.stop_proved {
            let identity = owner.identity();
            let recorded = Recorded {
                session_id: &self.info.id,
                pid: i64::from(identity.pid),
                start_token: &identity.start_token,
                scope_unit: &identity.scope_unit,
            };
            match self.host.reap_recorded(recorded).await {
                Some(doubt) => self.host.hold(&self.info.id, doubt),
                None => {
                    // A closed row recorded unknown is proved now; any other row stays as it is.
                    if self.host.transcripts.records().prove_closed_stop(&self.info.id).await.is_err() {
                        self.log(LogLevel::Warn, "the stop of a closed vendor session was not recorded as proved");
                    }
                }
            }
        }
        // Refused as a client until its tree is verified empty.
        self.host.owners.retain(owner);
        // Before the session can be started again.
        self.host.snapshots.release(&self.info.id);
        self.host.release(&self.live);
        self.host.activity.forget(&self.info.id);
        self.live.finished();
    }

    pub(super) async fn or_fail(&mut self, handled: Result<(), Fault>) {
        if let Err(fault) = handled {
            self.fail(fault).await;
        }
    }

    async fn command(&mut self, command: Command) {
        let (reply, handled) = match command {
            Command::Create(reply) => (reply, self.create().await),
            Command::Resume { leftover, reply } => (reply, self.resume(leftover).await),
            Command::Ready(reply) => (reply, self.ready().await),
            Command::Send { input, sent, claim, compaction, reply } => {
                let delivered = match self.compaction_refused().filter(|_| compaction) {
                    Some(refused) => Ok(Err(refused)),
                    None => self.send(input, sent, claim).await,
                };
                return self.answer(reply, delivered).await;
            }
            Command::Steer { input, sent, claim, seen, reply } => {
                let delivered = self.steer(input, sent, claim, seen).await;
                return self.answer(reply, delivered).await;
            }
            Command::Admit(reply) => {
                let _ = reply.send(self.admit());
                return;
            }
            Command::Decided { turn, decided, reply } => {
                let _ = reply.send(self.record_decision(&turn, decided).await);
                return;
            }
            Command::Record { change, reply } => (reply, self.apply(change).await),
        };
        match handled {
            Ok(()) => {
                let _ = reply.send(Ok(()));
            }
            Err(fault) => {
                let answer = fault.answer();
                self.fail(fault).await;
                let _ = reply.send(Err(answer));
            }
        }
    }

    /// Answers a delivery. A fault is recorded first: the session is stored as stopped before
    /// the caller hears of it.
    async fn answer(&mut self, reply: Reply, delivered: Result<Result<(), Failed>, Fault>) {
        let answer = match delivered {
            Ok(answer) => answer,
            Err(fault) => {
                let answer = Err(fault.answer());
                self.fail(fault).await;
                answer
            }
        };
        let _ = reply.send(answer);
    }

    pub(super) fn log(&self, level: LogLevel, message: &str) {
        self.host.logger.log(level, &format!("{message} session_id={}", self.info.id));
    }

    /// From here on the turns that end share one deadline for their snapshots.
    pub(super) fn end_together(&mut self) {
        self.ends_by.get_or_insert_with(|| Instant::now() + SNAPSHOT_CAP);
    }

    pub(super) fn fugue_turn(&self) -> Option<String> {
        self.live.gate().turn.clone()
    }

    pub(super) fn next_state(&self, kind: FactKind, reason: Option<WaitingReason>) -> Result<State, Fault> {
        let code = if kind == FactKind::TurnFailed { "vendor_failure" } else { "" };
        transition(self.state, Fact { kind, reason, code }).map(|(next, _)| next).map_err(|err| Fault::write("transition", "", &err))
    }

    /// A state change event with `next` in it.
    pub(super) fn state_event(next: State) -> Event {
        let mut event = Event::new(STATE_CHANGED);
        next.kind.as_str().clone_into(&mut event.state);
        next.reason.map_or("", WaitingReason::as_str).clone_into(&mut event.waiting_reason);
        event
    }

    pub(super) async fn transition(&mut self, kind: FactKind, reason: Option<WaitingReason>) -> Result<(), Fault> {
        let next = self.next_state(kind, reason)?;
        self.append(Self::state_event(next)).await?;
        self.state = next;
        Ok(())
    }

    /// Ends the start. The vault may have locked during it, before anything watched it, or after the watch set it waiting.
    async fn ready(&mut self) -> Result<(), Fault> {
        if self.state.kind == SessionState::Starting {
            self.transition(FactKind::Ready, None).await?;
        }
        self.vault_changed().await
    }

    async fn create(&mut self) -> Result<(), Fault> {
        let records = self.host.transcripts.records();
        records.create_session(self.info.clone()).await.map_err(|err| Fault::write("create_session", "", &err))?;
        self.host.publish_changes().await;
        self.host.transcripts.register_session(&self.info.id).map_err(|err| Fault::write("register_session", "", &err))?;
        self.attached = true;
        self.log_start("fresh");
        Ok(())
    }

    async fn resume(&mut self, leftover: bool) -> Result<(), Fault> {
        let next = self.next_state(FactKind::Resume, None)?;
        self.host.transcripts.register_session(&self.info.id).map_err(|err| Fault::write("register_session", "", &err))?;
        let mut starting = Event::new(STATE_CHANGED);
        SessionState::Starting.as_str().clone_into(&mut starting.state);
        starting.process_pid = self.info.process_pid;
        starting.process_start_token = self.info.process_start_token.clone();
        starting.process_scope_unit = self.info.process_scope_unit.clone();
        starting.permission_mode = self.info.permission_mode.clone();
        starting.effort = Some(self.info.effort.clone());
        self.append(starting).await?;
        // Before any frame of the new process is read: only the old one's runs are stored as not
        // ended here.
        self.settle().await?;
        self.state = next;
        if leftover {
            self.warn_leftover().await?;
        }
        self.attached = true;
        self.log_start("resume");
        Ok(())
    }

    /// Tells the user that the previous run may have left a command running.
    async fn warn_leftover(&mut self) -> Result<(), Fault> {
        let metadata = NoticeMetadata { level: "warning".to_owned(), code: LEFTOVER_NOTICE.to_owned(), ..Default::default() };
        let content = NoticeContent { text: LEFTOVER_TEXT.to_owned(), ..Default::default() };
        self.notice(Metadata::Notice(metadata), Content::Notice(content)).await
    }

    fn log_start(&self, mode: &str) {
        let info = &self.info;
        let line = format!(
            "vendor session started vendor={} account_id={} workspace_id={} root={} mode={mode}",
            info.vendor, info.account_id, info.workspace_id, info.workspace_root
        );
        self.log(LogLevel::Info, &line);
    }

    /// The crash hook, after a turn is recorded as running.
    pub(super) fn crash_point(&self) {
        if self.host.crash_point.as_deref() == Some(CRASH_TURN_ACTIVE) {
            std::process::exit(CRASH_EXIT_CODE);
        }
    }
}
