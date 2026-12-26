use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock};
use fugue_platform::errcode::{Code as ErrorCode, Error};
use fugue_platform::ids::Sequence;

use crate::{
    AuditEntry, Code, DraftValue, Field, FieldType, ItemError, Kind, Ports, Refusal, Request, ResolveError, Screen, Service, SessionInfo,
    Snapshot, Status,
};

struct Host {
    locked: AtomicBool,
    broken_redactor: AtomicBool,
    windows: AtomicUsize,
    /// `kind screen item draft` of each published request.
    published: Mutex<Vec<String>>,
    audited: Mutex<Vec<String>>,
    /// A clock the next question to the vault moves on.
    slow_vault: Mutex<Option<(Arc<FakeClock>, Duration)>>,
}

fn held<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ports for Host {
    fn session(&self, session_id: &str) -> Result<SessionInfo, Error> {
        if session_id == "gone" {
            return Err(Error::new(ErrorCode::NotFound, "no such session"));
        }
        let workspace = if session_id.starts_with('x') { "w2" } else { "w1" };
        Ok(SessionInfo { workspace_id: workspace.to_string(), label: format!("claude\u{202e} #{session_id}") })
    }

    fn publish(&self, workspace_id: &str, request: &Request) -> Result<usize, Error> {
        held(&self.published).push(format!(
            "{workspace_id} {} {} {} {:?} {}",
            request.kind.as_str(),
            request.screen,
            request.item_id,
            request.draft,
            request.session_label
        ));
        Ok(self.windows.load(Ordering::SeqCst))
    }

    fn audit(&self, entry: AuditEntry) {
        held(&self.audited).push(format!("{} {} {:?} {}", entry.kind.as_str(), entry.screen, entry.fields, entry.result));
    }

    fn holds_secret(&self, text: &str) -> Result<bool, Error> {
        if self.broken_redactor.load(Ordering::SeqCst) {
            return Err(Error::new(ErrorCode::Internal, "redactor unavailable"));
        }
        Ok(text.contains("sk-live") || text.contains("caf\u{e9}-key") || text.contains("e\u{301}-raw"))
    }

    fn vault_locked(&self) -> bool {
        if let Some((clock, took)) = held(&self.slow_vault).take() {
            clock.advance(took);
        }
        self.locked.load(Ordering::SeqCst)
    }
}

fn fixture() -> (Service, Arc<Host>, Arc<FakeClock>) {
    let host = Arc::new(Host {
        locked: AtomicBool::new(false),
        broken_redactor: AtomicBool::new(false),
        windows: AtomicUsize::new(1),
        published: Mutex::default(),
        audited: Mutex::default(),
        slow_vault: Mutex::default(),
    });
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_000_000)));
    let service = Service::new(Arc::clone(&host) as Arc<dyn Ports>, Arc::clone(&clock) as Arc<dyn Clock>, Arc::new(Sequence::new("r")));
    let mut form = Screen::new("things", "form", "Thing");
    form.item_kind = "thing".to_string();
    form.fields = vec![Field::new("name", FieldType::Text), Field::new("port", FieldType::Int)];
    form.item = Some(Arc::new(|workspace, item| match (workspace, item) {
        ("w1", "t1") => Ok(Snapshot::from([("name".to_string(), "saved".to_string())])),
        _ => Err(ItemError::NotVisible),
    }));
    form.draft_check = Some(Arc::new(|draft, saved| {
        let same = draft.get("name").is_some_and(|name| saved.get("name") == Some(name));
        if same {
            Err(Some("name".to_string()))
        } else {
            Ok(())
        }
    }));
    let list = Screen::new("things", "list", "Things");
    service.registry().register_module("things", vec![form, list]).unwrap_or_else(|err| panic!("{err}"));
    (service, host, clock)
}

fn draft(fields: &[(&str, &str)]) -> BTreeMap<String, DraftValue> {
    fields.iter().map(|(name, value)| (name.to_string(), DraftValue::Text(value.to_string()))).collect()
}

fn rule(result: Result<crate::Reply, Refusal>) -> (Code, String) {
    match result {
        Err(Refusal::Rule { code, field, .. }) => (code, field),
        other => panic!("expected a refusal by rule: {other:?}"),
    }
}

#[test]
fn a_prefill_is_delivered_with_cleaned_values_and_a_clean_label() {
    let (service, host, _) = fixture();
    let reply = service.prefill("s", "things.form", draft(&[("name", "a\u{301}b")])).unwrap_or_else(|_| panic!("refused"));
    assert_eq!(reply.status, Status::Delivered);
    assert_eq!(held(&host.published).as_slice(), ["w1 prefill things.form  {\"name\": \"\u{e1}b\"} claude #s"]);
    assert_eq!(held(&host.audited).as_slice(), ["prefill things.form [\"name\"] delivered"]);
}

#[test]
fn a_bad_field_refuses_the_whole_draft_and_nothing_is_sent() {
    let (service, host, _) = fixture();
    for (session, fields, want) in [
        ("a", vec![("name", "ok"), ("nope", "x")], (Code::UnknownField, "")),
        ("b", vec![("name", "ok"), ("api_token", "x")], (Code::SecretField, "")),
        ("c", vec![("name", "sk-live-1")], (Code::SecretField, "name")),
        // Only the normalised form is the known secret.
        ("d", vec![("name", "cafe\u{301}-key")], (Code::SecretField, "name")),
        ("e", vec![("name", "ok"), ("port", "x")], (Code::InvalidValue, "port")),
        ("f", vec![("name", "a\u{200b}")], (Code::InvalidValue, "name")),
    ] {
        let got = rule(service.prefill(session, "things.form", draft(&fields)));
        assert_eq!(got, (want.0, want.1.to_string()), "{session}");
    }
    assert!(held(&host.published).is_empty());
    let audited = held(&host.audited).join("\n");
    assert!(!audited.contains("sk-live") && !audited.contains("nope"), "{audited}");
}

#[test]
fn an_unchecked_value_is_never_sent() {
    let (service, host, _) = fixture();
    host.broken_redactor.store(true, Ordering::SeqCst);
    assert!(matches!(service.prefill("a", "things.form", draft(&[("name", "x")])), Err(Refusal::Failed(_))));
    host.broken_redactor.store(false, Ordering::SeqCst);
    host.locked.store(true, Ordering::SeqCst);
    assert_eq!(rule(service.prefill("b", "things.form", draft(&[("name", "x")]))).0, Code::VaultLocked);
    assert!(held(&host.published).is_empty());
}

#[test]
fn a_prefill_is_checked_against_the_item_this_session_last_opened() {
    let (service, host, clock) = fixture();
    service.open("s", "things.form", "t1").unwrap_or_else(|_| panic!("refused"));
    assert_eq!(rule(service.prefill("s", "things.form", draft(&[("name", "saved")]))), (Code::InvalidValue, "name".to_string()));
    // Another session, a failed open and ten minutes each leave no item behind.
    service.prefill("s2", "things.form", draft(&[("name", "saved")])).unwrap_or_else(|_| panic!("refused"));
    assert_eq!(rule(service.open("s", "things.form", "t9")).0, Code::ItemNotVisible);
    service.prefill("s", "things.form", draft(&[("name", "saved")])).unwrap_or_else(|_| panic!("refused"));
    service.open("s", "things.form", "t1").unwrap_or_else(|_| panic!("refused"));
    clock.advance(crate::OPENED_MEMORY);
    service.prefill("s", "things.form", draft(&[("name", "saved")])).unwrap_or_else(|_| panic!("refused"));
    assert_eq!(rule(service.open("x1", "things.form", "t1")).0, Code::ItemNotVisible);
    assert!(held(&host.published).last().is_some_and(|last| last.starts_with("w1 prefill things.form  ")));
}

#[test]
fn requests_are_limited_per_session_and_workspace_and_invalid_ones_count() {
    let (service, _, clock) = fixture();
    for _ in 0..crate::SESSION_LIMIT {
        assert_eq!(rule(service.open("s", "made.up", "")).0, Code::UnknownScreen);
    }
    let Err(Refusal::Rule { code: Code::RateLimited, retry_after, .. }) = service.open("s", "things.list", "") else {
        panic!("not limited");
    };
    assert_eq!(retry_after, crate::RATE_WINDOW);
    for _ in 0..crate::WORKSPACE_LIMIT - crate::SESSION_LIMIT {
        service.open("s2", "things.list", "").unwrap_or_else(|_| panic!("refused"));
    }
    assert_eq!(rule(service.open("s3", "things.list", "")).0, Code::RateLimited);
    service.open("x1", "things.list", "").unwrap_or_else(|_| panic!("refused"));
    clock.advance(crate::RATE_WINDOW);
    service.open("s", "things.list", "").unwrap_or_else(|_| panic!("refused"));
}

#[test]
fn a_muted_screen_declines_until_the_mute_ends_and_no_window_is_said() {
    let (service, host, clock) = fixture();
    assert!(service.mute("s", "made.up").is_err() && service.mute("gone", "things.list").is_err());
    service.mute("s", "things.list").unwrap_or_else(|err| panic!("{err}"));
    let declined = service.open("s", "things.list", "").unwrap_or_else(|_| panic!("refused"));
    assert_eq!(declined.status, Status::Declined);
    assert!(held(&host.published).is_empty());
    clock.advance(crate::MUTE_DURATION);
    host.windows.store(0, Ordering::SeqCst);
    let unseen = service.open("s", "things.list", "").unwrap_or_else(|_| panic!("refused"));
    assert_eq!((unseen.status, unseen.request_id.as_str()), (Status::NoWindow, ""));
}

#[test]
fn a_module_with_one_bad_screen_registers_none() {
    let (service, _, _) = fixture();
    let secret = |name: &str| {
        let mut screen = Screen::new("other", "bad", "Bad");
        screen.fields = vec![Field::new(name, FieldType::Text)];
        screen
    };
    for bad in [secret("password"), secret("Name"), Screen::new("things", "list", "Stolen"), Screen::new("other", "x.y", "Dot")] {
        let good = Screen::new("other", "good", "Good");
        assert!(service.registry().register_module("other", vec![good, bad]).is_err());
        assert!(service.registry().lookup("other.good").is_none());
    }
    assert_eq!(service.list_screens().len(), 2);
}

/// A screen with each rule a field can carry.
fn ruled(service: &Service) {
    let mut name = Field::new("name", FieldType::Text);
    name.max_bytes = 4;
    name.validate = Some(Arc::new(|value| value != "bad"));
    let mut owner = Field::new("owner", FieldType::Ref);
    owner.resolve = Some(Arc::new(|workspace, value| match (workspace, value) {
        ("w1", "me") => Ok(()),
        (_, "broken") => Err(ResolveError::Failed(Error::new(ErrorCode::Internal, "no store"))),
        _ => Err(ResolveError::NotResolved),
    }));
    let mut form = Screen::new("rules", "form", "Rules");
    form.fields = vec![name, owner];
    let mut sealed = Screen::new("rules", "sealed", "Sealed");
    sealed.needs_vault = true;
    service.registry().register_module("rules", vec![form, sealed]).unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn every_rule_of_a_field_refuses() {
    let (service, host, _) = fixture();
    ruled(&service);
    let fill = |session: &str, name: &str, value: &str| service.prefill(session, "rules.form", draft(&[(name, value)]));
    assert_eq!(rule(fill("a", "name", "abcde")), (Code::TooLarge, "name".to_string()));
    assert_eq!(rule(fill("b", "name", "bad")), (Code::InvalidValue, "name".to_string()));
    assert_eq!(rule(fill("c", "owner", "you")), (Code::InvalidValue, "owner".to_string()));
    assert!(matches!(fill("d", "owner", "broken"), Err(Refusal::Failed(_))));
    fill("e", "owner", "me").unwrap_or_else(|_| panic!("refused"));
    // Only what was sent is the known secret; composing hides it.
    assert_eq!(rule(fill("f", "name", "e\u{301}-raw")), (Code::SecretField, "name".to_string()));
    for (session, hidden) in [("g", "a\u{3164}"), ("h", "a\u{115f}"), ("i", "a\u{34f}"), ("j", "a\u{2800}")] {
        assert_eq!(rule(fill(session, "name", hidden)).0, Code::InvalidValue, "{hidden:?}");
    }
    assert_eq!(held(&host.published).len(), 1);
}

#[test]
fn a_draft_has_a_size_in_fields_and_in_bytes() {
    let (service, _, _) = fixture();
    let many: BTreeMap<String, DraftValue> = (0..=crate::MAX_DRAFT_FIELDS).map(|n| (format!("f{n}"), DraftValue::Bool(true))).collect();
    assert_eq!(rule(service.prefill("a", "things.form", many)).0, Code::TooLarge);
    let long: BTreeMap<String, DraftValue> = (0..9).map(|n| (format!("f{n}"), DraftValue::Text("x".repeat(1000)))).collect();
    assert_eq!(rule(service.prefill("b", "things.form", long)).0, Code::TooLarge);
}

#[test]
fn an_item_id_is_short_and_clean() {
    let (service, _, _) = fixture();
    let long = "t".repeat(crate::MAX_ITEM_ID_BYTES + 1);
    assert_eq!(rule(service.open("a", "things.form", &long)).0, Code::TooLarge);
    assert_eq!(rule(service.open("b", "things.form", "t\u{202e}1")).0, Code::InvalidValue);
}

#[test]
fn a_malformed_request_and_an_unknown_screen_are_recorded_without_the_agents_words() {
    let (service, host, _) = fixture();
    assert!(matches!(service.malformed("a", Kind::Open), Refusal::Rule { code: Code::InvalidValue, .. }));
    assert_eq!(rule(service.open("a", "sk-live.screen", "")).0, Code::UnknownScreen);
    assert_eq!(held(&host.audited).as_slice(), ["open  [] invalid_value", "open  [] unknown_screen"]);
    // Both count against the session.
    for _ in 2..crate::SESSION_LIMIT {
        service.open("a", "things.list", "").unwrap_or_else(|_| panic!("refused"));
    }
    assert_eq!(rule(service.open("a", "things.list", "")).0, Code::RateLimited);
}

#[test]
fn a_screen_that_needs_the_vault_is_not_opened_while_it_is_locked() {
    let (service, host, _) = fixture();
    ruled(&service);
    host.locked.store(true, Ordering::SeqCst);
    assert_eq!(rule(service.open("a", "rules.sealed", "")).0, Code::VaultLocked);
    service.open("a", "things.list", "").unwrap_or_else(|_| panic!("refused"));
}

#[test]
fn an_item_that_ages_out_while_the_vault_is_asked_is_forgotten() {
    let (service, host, clock) = fixture();
    service.open("s", "things.form", "t1").unwrap_or_else(|_| panic!("refused"));
    clock.advance(crate::OPENED_MEMORY - Duration::from_secs(1));
    *held(&host.slow_vault) = Some((Arc::clone(&clock), Duration::from_secs(2)));
    // Against the saved item this would be refused as no change.
    service.prefill("s", "things.form", draft(&[("name", "saved")])).unwrap_or_else(|_| panic!("refused"));
}
