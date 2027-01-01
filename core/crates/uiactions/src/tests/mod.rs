//! Fake ports and two fake modules of different shapes. Nothing here waits or reads a real clock.

mod draft;
mod join;
mod modules;
mod parity;
mod registry;
mod report;
mod request;
mod results;
mod service;
mod state;

use std::collections::BTreeMap;
use std::future::{ready, Future};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::{Code as ErrorCode, Error};
use fugue_platform::ids::{OsRandom, Sequence};

use crate::{
    Action, ActionAudit, Answer, Ask, At, AuditEntry, Code, Delivery, Draft, Effect, End, Field, FieldLife, Found, Invalid, Kind, Load,
    Ports, Refusal, Results, Role, Saved, Screen, Service, SessionInfo, Status, Target, TargetError, UiEvent, UiModule, Value,
};

pub(super) use modules::{Example, Sample, LONG_FIELDS};

/// Every fake future is ready at once, so no runtime is needed.
pub(super) fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
    }
}

/// Something a test does while a request is in its checks.
type During = Box<dyn FnOnce() + Send>;

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

pub(super) struct Host {
    /// A text that holds one of these holds a secret.
    pub(super) known: Mutex<Vec<String>>,
    /// The check of a secret fails.
    pub(super) unready: Mutex<bool>,
    pub(super) mark: Mutex<Option<u64>>,
    pub(super) delivery: Mutex<Delivery>,
    pub(super) events: Mutex<Vec<UiEvent>>,
    /// The mark each publish carried.
    pub(super) marks: Mutex<Vec<Option<u64>>>,
    pub(super) audit: Mutex<Vec<AuditEntry>>,
    /// Every text the secret check was asked about, and every stored name looked up.
    pub(super) asked: Mutex<Vec<String>>,
    pub(super) looked_up: Mutex<Vec<String>>,
    pub(super) during: Mutex<Option<During>>,
    /// The run of a session that is not in its first: another, or `None` once it ended.
    pub(super) runs: Mutex<BTreeMap<String, Option<u64>>>,
    /// The user's stops of a session.
    pub(super) stopped: Mutex<u64>,
    /// Done when the run of a session is asked.
    pub(super) on_run: Mutex<Option<During>>,
    /// Runs once, at the next text that is masked.
    pub(super) masking: Mutex<Option<During>>,
    /// Runs once, while the mode of a session is read.
    pub(super) reading_mode: Mutex<Option<During>>,
    /// The requests put before the user: label, body and effect, in order.
    pub(super) asks: Mutex<Vec<(&'static str, String, Effect)>>,
    /// The owner's word on each: `None` while it waits; `claimed` once started.
    pub(super) endings: Mutex<BTreeMap<String, Option<End>>>,
    pub(super) claimed: Mutex<Vec<String>>,
    pub(super) planning: Mutex<bool>,
    pub(super) steps: Mutex<Vec<ActionAudit>>,
    /// The session of each of `asks`.
    pub(super) asked_by: Mutex<Vec<String>>,
    /// Runs once, when the owner has taken a request.
    pub(super) on_ask: Mutex<Option<During>>,
    /// Runs once, when the owner has taken a claim.
    pub(super) claiming: Mutex<Option<During>>,
    /// The sessions whose waiting action was taken back.
    pub(super) retracted: Mutex<Vec<String>>,
}

impl Ports for Host {
    fn session<'a>(&'a self, session_id: &'a str) -> Answer<'a, Result<SessionInfo, Error>> {
        let found = match session_id {
            "gone" => Err(Error::new(ErrorCode::NotFound, "no such session")),
            // Every `w2` session is of the second workspace.
            id => Ok(SessionInfo {
                workspace_id: if id.starts_with("w2") { "w2" } else { "w1" }.to_string(),
                label: format!("agent\u{202e}\n #{id}{}", "x".repeat(60)),
            }),
        };
        Box::pin(ready(found))
    }

    fn holds_secret<'a>(&'a self, text: &'a str) -> Answer<'a, Result<bool, Error>> {
        lock(&self.asked).push(text.to_string());
        let during = lock(&self.during).take();
        if let Some(during) = during {
            during();
        }
        let held = match *lock(&self.unready) {
            true => Err(Error::new(ErrorCode::Unavailable, "not ready")),
            false => Ok(lock(&self.known).iter().any(|value| text.contains(value.as_str()))),
        };
        Box::pin(ready(held))
    }

    fn secret_visible<'a>(&'a self, workspace_id: &'a str, name: &'a str) -> Answer<'a, Result<bool, Error>> {
        lock(&self.looked_up).push(name.to_string());
        Box::pin(ready(Ok(workspace_id == "w1" && name == "stored-one")))
    }

    fn unlock_mark(&self) -> Option<u64> {
        *lock(&self.mark)
    }

    fn session_run(&self, session_id: &str) -> Option<u64> {
        let on_run = lock(&self.on_run).take();
        if let Some(on_run) = on_run {
            on_run();
        }
        lock(&self.runs).get(session_id).copied().unwrap_or(Some(1))
    }

    fn stops(&self, _session_id: &str) -> u64 {
        *lock(&self.stopped)
    }

    fn publish(&self, _workspace_id: &str, event: UiEvent, mark: Option<u64>) -> Delivery {
        let delivery = *lock(&self.delivery);
        lock(&self.marks).push(mark);
        if delivery == Delivery::Delivered {
            lock(&self.events).push(event);
        }
        delivery
    }

    fn audit(&self, entry: AuditEntry) {
        lock(&self.audit).push(entry);
    }

    fn ask(&self, ask: Ask<'_>) -> Result<String, Error> {
        let mut asks = lock(&self.asks);
        let mut asked_by = lock(&self.asked_by);
        // As the owner does: one action of a session waits.
        let waits = |at: &usize| lock(&self.endings).get(&format!("ask-{}", at + 1)) == Some(&None);
        let claimed = |at: &usize| lock(&self.claimed).contains(&format!("ask-{}", at + 1));
        if (0..asks.len()).any(|at| asked_by[at] == ask.session_id && waits(&at) && !claimed(&at)) {
            return Err(Error::new(ErrorCode::FailedPrecondition, "session already has an action that waits for the user"));
        }
        asked_by.push(ask.session_id.to_string());
        asks.push((ask.label, ask.body, ask.effect));
        let id = format!("ask-{}", asks.len());
        // As the owner does: nothing waits behind a locked vault.
        let ending = lock(&self.mark).is_none().then_some(End::Withdrawn);
        lock(&self.endings).insert(id.clone(), ending);
        drop((asks, asked_by));
        let on_ask = lock(&self.on_ask).take();
        if let Some(on_ask) = on_ask {
            on_ask();
        }
        Ok(id)
    }

    fn claim(&self, request_id: &str) -> Result<(), Error> {
        let claiming = lock(&self.claiming).take();
        if let Some(claiming) = claiming {
            claiming();
        }
        let mut claimed = lock(&self.claimed);
        let waits = lock(&self.endings).get(request_id) == Some(&None);
        if !waits || claimed.iter().any(|id| id == request_id) || lock(&self.mark).is_none() {
            return Err(Error::new(ErrorCode::InteractionAlreadyAnswered, "ended"));
        }
        claimed.push(request_id.to_string());
        Ok(())
    }

    fn retract(&self, session_id: &str) {
        lock(&self.retracted).push(session_id.to_string());
    }

    fn ending(&self, request_id: &str) -> Option<End> {
        lock(&self.endings).get(request_id).copied().flatten()
    }

    fn planning<'a>(&'a self, _session_id: &'a str) -> Answer<'a, Result<bool, Error>> {
        let reading = lock(&self.reading_mode).take();
        if let Some(reading) = reading {
            reading();
        }
        Box::pin(ready(Ok(*lock(&self.planning))))
    }

    fn mask<'a>(&'a self, text: &'a str) -> Answer<'a, Result<String, Error>> {
        let masking = lock(&self.masking).take();
        if let Some(masking) = masking {
            masking();
        }
        let masked = match *lock(&self.unready) {
            true => Err(Error::new(ErrorCode::Unavailable, "not ready")),
            false => Ok(lock(&self.known).iter().fold(text.to_string(), |text, value| text.replace(value.as_str(), "***"))),
        };
        Box::pin(ready(masked))
    }

    fn audit_action(&self, entry: ActionAudit) {
        lock(&self.steps).push(entry);
    }
}

pub(super) struct Fixture {
    pub(super) host: Arc<Host>,
    pub(super) clock: Arc<FakeClock>,
    pub(super) service: Arc<Service>,
    pub(super) results: Arc<Results>,
}

pub(super) fn start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_793_613_600)
}

pub(super) fn fixture() -> Fixture {
    let host = Arc::new(Host {
        known: Mutex::new(Vec::new()),
        unready: Mutex::new(false),
        mark: Mutex::new(Some(7)),
        delivery: Mutex::new(Delivery::Delivered),
        events: Mutex::new(Vec::new()),
        marks: Mutex::new(Vec::new()),
        audit: Mutex::new(Vec::new()),
        asked: Mutex::new(Vec::new()),
        looked_up: Mutex::new(Vec::new()),
        during: Mutex::new(None),
        runs: Mutex::new(BTreeMap::new()),
        stopped: Mutex::default(),
        on_run: Mutex::new(None),
        masking: Mutex::new(None),
        reading_mode: Mutex::new(None),
        asks: Mutex::default(),
        endings: Mutex::default(),
        claimed: Mutex::default(),
        planning: Mutex::new(false),
        steps: Mutex::default(),
        asked_by: Mutex::default(),
        on_ask: Mutex::default(),
        claiming: Mutex::default(),
        retracted: Mutex::default(),
    });
    let clock = Arc::new(FakeClock::new(start()));
    let results = Arc::new(Results::new(Arc::new(OsRandom)));
    let service = Service::new(host.clone(), clock.clone(), Arc::new(Sequence::new("req")), Arc::clone(&results));
    service.register(Arc::new(Example)).unwrap();
    service.register(Arc::new(Sample)).unwrap();
    Fixture { host, clock, service: Arc::new(service), results }
}

pub(super) fn item(folder: &str, id: &str) -> Target {
    Target::default().with("folder", folder).with("id", id)
}

pub(super) fn text(value: &str) -> Value {
    Value::Text(value.to_string())
}

pub(super) fn draft(fields: &[(&str, Value)]) -> Draft {
    fields.iter().map(|(name, value)| (name.to_string(), value.clone())).collect()
}

/// A list of one entry.
pub(super) fn entries(attributes: &[(&str, Value)]) -> Value {
    Value::List(vec![attributes.iter().map(|(name, value)| (name.to_string(), value.clone())).collect::<BTreeMap<_, _>>()])
}

/// The code and field of a refusal.
pub(super) fn why(outcome: Result<Status, Refusal>) -> (Code, String) {
    match outcome {
        Err(Refusal::Rule { code, field, .. }) => (code, field),
        other => panic!("not a refusal: {other:?}"),
    }
}
