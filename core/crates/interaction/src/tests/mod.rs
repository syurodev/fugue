//! The fail-closed cases of the owner: each test is one way a request could be allowed by
//! mistake.

mod action;
mod grants;
mod guards;
mod limits;
mod owner;
mod parity;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Sequence;

use crate::{vendor_operation_key, Binding, Choice, Config, Decision, Event, Kind, Outcome, Owner, Spec, TagPolicy, Ticket};

#[derive(Default)]
pub(crate) struct Tags {
    pub(crate) confirm: AtomicBool,
    pub(crate) revision: Mutex<u64>,
}

impl TagPolicy for Tags {
    fn requires_confirmation(&self, _: &str) -> bool {
        self.confirm.load(Ordering::SeqCst)
    }

    fn policy_revision(&self, _: &str) -> u64 {
        *self.revision.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Host {
    pub(crate) owner: Owner,
    pub(crate) clock: Arc<FakeClock>,
    pub(crate) unlocked: Arc<AtomicBool>,
    pub(crate) tags: Arc<Tags>,
    /// Seconds since boot, apart from the wall clock.
    pub(crate) uptime: Arc<AtomicU64>,
    events: Arc<Mutex<Vec<String>>>,
}

impl Host {
    pub(crate) fn new() -> Self {
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_000_000)));
        let unlocked = Arc::new(AtomicBool::new(true));
        let tags = Arc::new(Tags::default());
        let events = Arc::new(Mutex::new(Vec::new()));
        let (vault, seen) = (Arc::clone(&unlocked), Arc::clone(&events));
        let uptime = Arc::new(AtomicU64::new(100));
        let since_boot = Arc::clone(&uptime);
        let owner = Owner::new(Config {
            clock: Arc::clone(&clock) as Arc<dyn Clock>,
            uptime: Box::new(move || Duration::from_secs(since_boot.load(Ordering::SeqCst))),
            ids: Arc::new(Sequence::new("id")),
            incarnation: "host-1".to_string(),
            tags: Some(Arc::clone(&tags) as Arc<dyn TagPolicy>),
            vault_unlocked: Box::new(move || vault.load(Ordering::SeqCst)),
            events: Box::new(move |event| {
                let line = match event {
                    Event::Requested(ticket) => format!("requested {}", ticket.request_id),
                    Event::Resolved(resolved) => format!("resolved {} {}", resolved.request_id, resolved.outcome.as_str()),
                };
                seen.lock().unwrap_or_else(PoisonError::into_inner).push(line);
            }),
        });
        Self { owner, clock, unlocked, tags, uptime, events }
    }

    pub(crate) fn events(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn clock_in(&self, seconds: u64) -> std::time::SystemTime {
        self.clock.now() + Duration::from_secs(seconds)
    }

    pub(crate) fn lock_vault(&self) {
        self.unlocked.store(false, Ordering::SeqCst);
        self.owner.on_vault_locked();
    }

    pub(crate) fn unlock_vault(&self) {
        self.unlocked.store(true, Ordering::SeqCst);
    }

    pub(crate) fn open(&self, spec: Spec) -> Ticket {
        self.owner.ensure(spec).unwrap_or_else(|err| panic!("ensure: {err}")).0
    }

    pub(crate) fn answer(&self, id: &str, outcome: Outcome, option: &str) -> Result<Ticket, Error> {
        self.owner.answer(decision(id, outcome, option))
    }
}

pub(crate) fn decision(id: &str, outcome: Outcome, option: &str) -> Decision {
    Decision {
        incarnation: "host-1".to_string(),
        request_id: id.to_string(),
        outcome,
        option_id: option.to_string(),
        text: String::new(),
        answers: Vec::new(),
        answered_by: "app/1".to_string(),
    }
}

pub(crate) fn choice(id: &str) -> Choice {
    Choice { id: id.to_string(), label: id.to_uppercase(), description: String::new() }
}

/// A vendor's tool permission request.
pub(crate) fn relayed(session: &str, turn: &str, request: &str, command: &str) -> Spec {
    Spec {
        operation_id: vendor_operation_key(session, turn, request).unwrap_or_default(),
        kind: Kind::Confirm,
        summary: "Bash".to_string(),
        detail: command.to_string(),
        relayed: true,
        options: vec![choice("allow"), choice("allow_session"), choice("deny")],
        binding: Binding {
            session_id: session.to_string(),
            turn_id: turn.to_string(),
            vendor_request_id: request.to_string(),
            tool_name: "Bash".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    }
}

/// A check of one of Fugue's own tools that may be granted for the session.
pub(crate) fn native(session: &str, attempt: &str) -> Spec {
    Spec {
        operation_id: format!("native:inv:{attempt}:1"),
        kind: Kind::Confirm,
        summary: "Run a command".to_string(),
        offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession],
        binding: Binding {
            session_id: session.to_string(),
            workspace_id: "w1".to_string(),
            invocation_id: "inv".to_string(),
            attempt_id: attempt.to_string(),
            check_generation: 1,
            tool_name: "fugue_secret_run".to_string(),
            grant_scope_key: "secret:a".to_string(),
            args_digest: "d1".to_string(),
            target_revision: "r1".to_string(),
            ..Binding::default()
        },
        ..Spec::default()
    }
}

pub(crate) fn code<T>(result: Result<T, Error>) -> Code {
    match result {
        Ok(_) => panic!("expected a refusal"),
        Err(err) => err.code(),
    }
}
