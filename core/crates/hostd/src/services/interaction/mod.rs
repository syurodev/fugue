//! Purpose: what vendor sessions ask the user, and the answers: the relay of a vendor's permission
//! requests and questions, `fugue.interaction.v1.InteractionService`, the `interaction` topic and
//! the one timer that expires requests. The port of the interaction part of `internal/app` and of
//! the Claude relay, over `fugue-interaction`, whose owner decides what an answer may do.
//! Only the desktop app lists, follows and answers.
//! Owner: interaction (FUG-623).
//! Callers: `main` (also for the policy hook of the workspace service) and `services/vendor` (the
//! relay seam).

mod actions;
mod answer;
mod asked_spec;
mod card;
mod native;
mod relay;
mod replay;
mod rpc;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use fugue_interaction::{since_boot, Config, Event, Owner};
use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{IdGenerator, OsRandom, Random};
use fugue_secretstore::{SecretService, SecretStore};
use fugue_vault::{State as VaultState, Vault};
use serde::Serialize;
use tokio::sync::{oneshot, Notify};
use tokio_util::sync::CancellationToken;

use super::transcript::Protected;
use super::vendor::{go_json, PendingRequests, RequestRelay};
use crate::config::LogLevel;
use crate::events::{self, EventHub, DEFAULT_RING_CAP};
use crate::log::HostLogger;

pub(crate) use actions::Action;
#[cfg(test)]
pub(crate) use answer::{Given, Reply};
pub(crate) use native::Answer;
pub(crate) use rpc::routes;

const TOPIC: &str = "interaction";

/// What the workspace service calls when the policy of a workspace changed: no grant given under
/// it lasts. It does not block.
pub(crate) fn policy_hook(approvals: &Arc<Approvals>) -> Arc<dyn Fn(&str) + Send + Sync> {
    let approvals = Arc::clone(approvals);
    Arc::new(move |workspace: &str| approvals.invalidate_workspace(workspace))
}
const REQUESTED: &str = "requested";
const RESOLVED: &str = "resolved";

/// What the service is built from.
pub(crate) struct Ports {
    pub(crate) hub: Arc<EventHub>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) vault: Vault,
    /// Saves the value of a secret answer.
    pub(crate) secrets: Arc<SecretService>,
    /// Reads the stored value a secret answer names.
    pub(crate) values: SecretStore,
    /// Masks what was typed for a secret question, before the vendor can echo it.
    pub(crate) redactor: Arc<Protected>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) ids: Arc<dyn IdGenerator>,
}

/// Who waits for the end of a request: one task per request that a vendor still waits on.
#[derive(Default)]
struct Waiters(Mutex<HashMap<String, oneshot::Sender<()>>>);

impl Waiters {
    fn held(&self) -> MutexGuard<'_, HashMap<String, oneshot::Sender<()>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register(&self, request_id: &str) -> oneshot::Receiver<()> {
        let (end, ended) = oneshot::channel();
        self.held().insert(request_id.to_owned(), end);
        ended
    }

    fn end(&self, request_id: &str) {
        // Dropping the sender wakes the waiter.
        self.held().remove(request_id);
    }
}

pub(crate) struct Approvals {
    owner: Arc<Owner>,
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
    vault: Vault,
    /// Read by the tests of the runtime too.
    pub(crate) secrets: Arc<SecretService>,
    values: SecretStore,
    redactor: Arc<Protected>,
    clock: Arc<dyn Clock>,
    waiters: Arc<Waiters>,
    /// The cards of Fugue's own tools.
    native: native::NativeCards,
    /// Who keeps the records of what the user is asked to do.
    listener: actions::Listener,
    stops: actions::Stops,
    answered: replay::Replay,
    /// Ends the expiry timer.
    stop: CancellationToken,
}

#[derive(Serialize)]
struct Ended<'a> {
    request_id: &'a str,
    outcome: &'static str,
}

/// What the owner tells goes to the topic. It runs under the owner's lock: it only publishes,
/// wakes and never calls the owner.
fn publisher(
    hub: Arc<EventHub>,
    logger: Arc<HostLogger>,
    waiters: Arc<Waiters>,
    changed: Arc<Notify>,
    listener: actions::Listener,
) -> impl Fn(Event<'_>) + Send + Sync {
    move |event| {
        if let (Event::Resolved(end), Some(listener)) = (&event, listener.get()) {
            listener(end.request_id, end.outcome);
        }
        let (kind, payload, ended) = match event {
            Event::Requested(ticket) => (REQUESTED, view::requested(ticket), None),
            Event::Resolved(end) => {
                let payload = go_json(&Ended { request_id: end.request_id, outcome: end.outcome.as_str() });
                (RESOLVED, payload, Some(end.request_id))
            }
        };
        if let Err(err) = hub.publish(TOPIC, events::Event::new(kind, payload)) {
            logger.log(LogLevel::Warn, &format!("publish an interaction event: {}", err.code()));
        }
        // After the news is out: what the waiter does follows it.
        if let Some(request_id) = ended {
            waiters.end(request_id);
        }
        changed.notify_one();
    }
}

/// Expires what is past its deadline. It sleeps until the nearest one, or until a change.
async fn expire(owner: Arc<Owner>, changed: Arc<Notify>, stop: CancellationToken) {
    loop {
        let due = owner.next_expiry();
        let timer = async move {
            match due {
                Some(wait) => tokio::time::sleep(wait).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = stop.cancelled() => return,
            () = changed.notified() => {}
            () = timer => owner.expire_due(),
        }
    }
}

impl Approvals {
    /// Registers the topic and the lock guard, and starts the timer.
    pub(crate) fn open(ports: Ports) -> Result<Arc<Self>, Error> {
        let Ports { hub, logger, vault, secrets, values, redactor, clock, ids } = ports;
        let waiters = Arc::new(Waiters::default());
        let changed = Arc::new(Notify::new());
        let listener = actions::Listener::default();
        let gate = vault.clone();
        let owner = Arc::new(Owner::new(Config {
            clock: Arc::clone(&clock),
            uptime: Box::new(since_boot),
            ids,
            incarnation: hub.incarnation().to_owned(),
            tags: None,
            vault_unlocked: Box::new(move || gate.snapshot().state == VaultState::Unlocked),
            events: Box::new(publisher(
                Arc::clone(&hub),
                Arc::clone(&logger),
                Arc::clone(&waiters),
                Arc::clone(&changed),
                Arc::clone(&listener),
            )),
        }));
        // Weak: the hub must not keep itself alive through the owner's events.
        let read = Arc::downgrade(&owner);
        hub.register_app_only(TOPIC, DEFAULT_RING_CAP, move || Ok(view::snapshot(read.upgrade().as_deref())))?;
        let stop = CancellationToken::new();
        tokio::spawn(expire(Arc::clone(&owner), changed, stop.clone()));
        let mut salt = [0; 32];
        OsRandom.fill(&mut salt).map_err(|_| Error::new(Code::Internal, "generate the digest salt of answers"))?;
        let answered = replay::Replay::new(salt);
        let service = Arc::new(Self {
            owner,
            hub,
            logger,
            vault,
            secrets,
            values,
            redactor,
            clock,
            waiters,
            native: Default::default(),
            listener,
            stops: Default::default(),
            answered,
            stop,
        });
        let guarded: Weak<Self> = Arc::downgrade(&service);
        service.vault.register_lock_guard(move |snapshot| {
            if let Some(service) = guarded.upgrade().filter(|_| snapshot.state != VaultState::Unlocked) {
                service.on_lock();
            }
        });
        Ok(service)
    }

    /// Every request ends, and what the topic keeps of them goes with the ring: a client that
    /// resumes afterwards gets a snapshot.
    fn on_lock(&self) {
        self.owner.on_vault_locked();
        self.hub.clear_ring(TOPIC);
        self.answered.clear();
    }

    fn unlocked(&self) -> bool {
        self.vault.snapshot().state == VaultState::Unlocked
    }

    /// The seam the session runtime asks through.
    pub(crate) fn relay(self: &Arc<Self>) -> Arc<dyn RequestRelay> {
        Arc::new(relay::Relay(Arc::clone(self)))
    }

    /// The configuration of a workspace changed: no grant given under it lasts, and no card of
    /// Fugue's own tools either.
    pub(crate) fn invalidate_workspace(&self, workspace_id: &str) {
        self.owner.invalidate_workspace_grants(workspace_id);
        self.native.end(&self.owner, workspace_id);
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> Vec<fugue_interaction::Ticket> {
        self.owner.pending()
    }

    /// For the tests of what only a request of Fugue's own tools does: nothing serves those yet.
    #[cfg(test)]
    pub(crate) fn owner(&self) -> &Owner {
        &self.owner
    }

    /// The host stops: every request ends and nothing new is asked.
    pub(crate) fn shutdown(&self) {
        self.stop.cancel();
        self.owner.shutdown();
    }
}

/// What the session tree counts.
impl PendingRequests for Approvals {
    fn pending(&self) -> (Vec<String>, u64) {
        // Read under the owner's lock, where its events are published: a count is never newer
        // than the sequence given with it.
        let (tickets, sequence) = self.owner.pending_with(|| self.hub.sequence(TOPIC));
        (tickets.iter().map(|ticket| ticket.request.binding.session_id.clone()).collect(), sequence)
    }
}

#[cfg(test)]
#[path = "../../tests/interaction_expiry.rs"]
mod tests;
