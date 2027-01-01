//! Fake ports and two fake modules of different shapes. Nothing here waits or reads a real clock.

mod draft;
mod parity;
mod registry;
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
    Answer, At, AuditEntry, Code, Delivery, Draft, Field, Found, Invalid, Kind, Load, Ports, Refusal, Results, Role, Saved, Screen,
    Service, SessionInfo, Status, Target, TargetError, UiEvent, UiModule, Value,
};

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
    /// Done when the run of a session is asked.
    pub(super) on_run: Mutex<Option<During>>,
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
}

/// Items under a folder and an id, views, and reads that wait for a click under `far`.
pub(super) struct Example;

impl UiModule for Example {
    fn id(&self) -> &'static str {
        "example"
    }

    fn screens(&self) -> Vec<Screen> {
        let editor = Screen::new("example.editor", "Example")
            .target("folder", 1100)
            .target("id", 1100)
            .view("form")
            .view("preview")
            .field(Field::new("title", "Title", Kind::Text).max_bytes(100))
            .field(Field::new("address", "Address", Kind::HostName))
            .field(Field::new("count", "Count", Kind::Int { min: -5, max: 999_999 }))
            .field(Field::new("mode", "Mode", Kind::Enum(&["alpha", "beta"])))
            .field(Field::new("enabled", "Enabled", Kind::Bool))
            .field(Field::new("file", "File", Kind::Path))
            .field(Field::new("parent", "Parent", Kind::Ref))
            .field(Field::new("notes", "Notes", Kind::Multiline { syntax: "text" }))
            .user_only("passphrase")
            .user_only("code");
        vec![editor, Screen::new("example.locked", "Locked").needs_vault()]
    }

    fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
        // The canonical form is lower case.
        let folder = target.get("folder").unwrap_or_default().to_lowercase();
        let id = target.get("id").unwrap_or_default().to_lowercase();
        let answers = |target| Ok(Found { target, saved: Saved::new(), load: Load::Auto });
        let found = match id.as_str() {
            // A module that answers a target its screen does not have.
            "empty" => answers(Target::default()),
            "short" => answers(Target::default().with("id", "1")),
            "bidi" => answers(item("a", "1\u{202e}")),
            "broken" => Err(TargetError::Failed(Error::new(ErrorCode::Internal, "the read failed"))),
            "1" | "2" if at.workspace == "w1" => Ok(Found {
                target: Target::default().with("folder", &folder).with("id", &id),
                saved: Saved::from([("title".to_string(), Value::Text("First".to_string()))]),
                load: if folder == "far" { Load::OnClick } else { Load::Auto },
            }),
            _ => Err(TargetError::NotVisible),
        };
        Box::pin(ready(found))
    }

    fn check<'a>(&'a self, _at: At<'a>, draft: &'a Draft, saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        let title = draft.get("title").and_then(Value::as_text);
        let parent = draft.get("parent").and_then(Value::as_text);
        let checked = match title {
            Some("boom") => Err(Invalid::Failed(Error::new(ErrorCode::Internal, "the check failed"))),
            Some("whole") => Err(Invalid::Whole),
            Some("bad") => Err(Invalid::Field("title")),
            // Only an item that is saved may be kept as it is.
            Some("same") if saved.is_empty() => Err(Invalid::Field("title")),
            _ if parent.is_some_and(|parent| parent != "root") => Err(Invalid::Field("parent")),
            _ => Ok(()),
        };
        Box::pin(ready(checked))
    }
}

/// No items: a form with a list, a stored secret by name, and fields that decide where they go.
pub(super) struct Sample;

impl UiModule for Sample {
    fn id(&self) -> &'static str {
        "sample"
    }

    fn screens(&self) -> Vec<Screen> {
        let entry = vec![
            Field::new("label", "Label", Kind::Text).max_bytes(20),
            Field::new("address", "Address", Kind::HostName).role(Role::Endpoint),
            Field::new("port", "Port", Kind::Int { min: 1, max: 65535 }),
            Field::new("token", "Stored token", Kind::SecretRef),
        ];
        let bundle = Screen::new("sample.bundle", "Bundle")
            .field(Field::new("name", "Name", Kind::Text))
            .field(Field::new("access_token", "Stored token", Kind::SecretRef).role(Role::Endpoint))
            .field(Field::new("anchor", "Anchor", Kind::Text).role(Role::TrustAnchor))
            .field(Field::new("entries", "Entries", Kind::List(entry)))
            .field(Field::new("short", "Short", Kind::List(vec![Field::new("label", "Label", Kind::Text)])).max_bytes(10))
            .view("summary");
        // A screen with a target in a module that resolves none.
        vec![bundle, Screen::new("sample.bare", "Bare").target("id", 16)]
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
        on_run: Mutex::new(None),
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
