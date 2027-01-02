//! The ports over the services of a test host, and the watchers.

use std::collections::HashSet;
use std::sync::Arc;

use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::uiactions::v1 as pb;
use fugue_uiactions::{
    Answer, At, Code, Delivery, Draft, Field, Invalid, Kind, Load, Refusal, Saved, Screen, Status, Target, UiEvent, UiModule, Value,
    WORKSPACE_LIMIT,
};
use fugue_vault::Vault;
use fugue_vendorstore::Session;

use super::rpc::stamped;
use super::watchers::{Watch, Watchers};
use super::UiHost;
use crate::services::served::{Host, Setup, PASSWORD};

const SESSION: &str = "session-abcd1234";
const STORED: &str = "the-stored-value-123";

/// A module of the test: its check locks the vault when the note says so.
struct Probe(Vault);

impl UiModule for Probe {
    fn id(&self) -> &'static str {
        "probe"
    }

    fn screens(&self) -> Vec<Screen> {
        let entry = vec![Field::new("label", "Label", Kind::Text), Field::new("key", "Key", Kind::SecretRef)];
        vec![Screen::new("probe.form", "Probe")
            .field(Field::new("note", "Note", Kind::Text))
            .field(Field::new("key", "Key", Kind::SecretRef))
            .field(Field::new("body", "Body", Kind::Multiline { syntax: "sh" }))
            .field(Field::new("entries", "Entries", Kind::List(entry)))]
    }

    fn check<'a>(&'a self, _at: At<'a>, draft: &'a Draft, _saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        Box::pin(async move {
            let note = draft.get("note").and_then(Value::as_text);
            if matches!(note, Some("lock" | "relock")) {
                self.0.lock();
            }
            if note == Some("relock") {
                self.0.unlock(Secret::new(PASSWORD.into())).await.map_err(Invalid::Failed)?;
            }
            Ok(())
        })
    }
}

struct Fixture {
    host: Host,
    ui: Arc<UiHost>,
}

async fn fixture() -> Fixture {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    for (id, workspace) in [(SESSION, "w1"), ("session-elsewhere", "w2"), ("session-unbound", "")] {
        let session = Session {
            id: id.to_owned(),
            vendor: "claude".to_owned(),
            account_id: "default".to_owned(),
            role: "assistant".to_owned(),
            state: "ready".to_owned(),
            workspace_id: workspace.to_owned(),
            ..Session::default()
        };
        host.core.transcripts.records().create_session(session).await.unwrap();
    }
    for (command, name, scope, value) in [("c1", "everywhere", "", STORED), ("c2", "one-workspace", "w1", "another-value-456")] {
        let kind = match scope {
            "" => secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL,
            _ => secretspb::SecretScopeKind::SECRET_SCOPE_KIND_WORKSPACE,
        };
        let request = secretspb::PutSecretRequest {
            command_id: command.to_owned(),
            scope_kind: kind.into(),
            scope_id: scope.to_owned(),
            name: name.to_owned(),
            value: value.as_bytes().to_vec(),
            ..Default::default()
        };
        app.put_secret(request).await.unwrap();
    }
    let ui = Arc::clone(host.core.ui.get().unwrap());
    ui.register(Arc::new(Probe(host.core.vault.clone()))).unwrap();
    Fixture { host, ui }
}

impl Fixture {
    fn watch(&self, workspace: &str) -> Watch {
        let screens = ["probe.form", "secrets.list", "ssh.config"].map(str::to_owned);
        self.ui.watchers.watch(workspace.to_owned(), screens.into())
    }

    async fn fill(&self, session: &str, fields: &[(&str, Value)]) -> Result<Status, Refusal> {
        let draft: Draft = fields.iter().map(|(name, value)| (name.to_string(), value.clone())).collect();
        self.ui.service.prefill(session, "probe.form", Target::default(), draft).await
    }

    fn taken(&self, watch: &Watch) -> Option<pb::WatchResponse> {
        self.ui.watchers.take(watch.id())
    }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn code(outcome: Result<Status, Refusal>) -> (Code, String) {
    match outcome {
        Err(Refusal::Rule { code, field, .. }) => (code, field),
        other => panic!("not a refusal: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_event_carries_the_session_and_each_field_as_the_app_shows_it() {
    let f = fixture().await;
    let watch = f.watch("w1");
    let entry = [("label".to_owned(), text("first")), ("key".to_owned(), text("everywhere"))].into_iter().collect();
    let sent = [("key", text("one-workspace")), ("body", text("a\r\nb")), ("entries", Value::List(vec![entry]))];
    assert_eq!(f.fill(SESSION, &sent).await.unwrap(), Status::Delivered);
    let event = f.taken(&watch).unwrap();
    let event = event.event.as_option().unwrap();
    assert_eq!((event.session_label.as_str(), event.screen.as_str(), event.title.as_str()), ("claude #1234", "probe.form", "Probe"));
    assert!(event.load.as_known() == Some(pb::UiLoad::UI_LOAD_ON_CLICK) && event.expires_at.as_option().is_some());
    let kinds: Vec<_> = event.draft.iter().map(|value| (value.name.as_str(), value.kind.as_known().unwrap())).collect();
    use pb::UiFieldKind as K;
    let want = [("key", K::UI_FIELD_KIND_SECRET_REF), ("body", K::UI_FIELD_KIND_MULTILINE), ("entries", K::UI_FIELD_KIND_LIST)];
    assert_eq!(kinds, want);
    assert_eq!((event.draft[1].value.as_str(), event.draft[1].syntax.as_str()), ("a\nb", "sh"));
    let values: Vec<_> = event.draft[2].entries[0].values.iter().map(|value| (value.name.as_str(), value.value.as_str())).collect();
    assert_eq!(values, [("label", "first"), ("key", "everywhere")]);
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e02_a_stored_value_passes_no_field_and_a_name_is_seen_in_its_workspace_alone() {
    let f = fixture().await;
    let watch = f.watch("w1");
    let held = format!("run --with {STORED} now");
    assert_eq!(code(f.fill(SESSION, &[("body", text(&held))]).await), (Code::SecretField, "body".to_owned()));
    assert_eq!(code(f.fill(SESSION, &[("note", text(STORED))]).await), (Code::SecretField, "note".to_owned()));
    assert!(f.taken(&watch).is_none());
    assert_eq!(code(f.fill(SESSION, &[("key", text("missing"))]).await), (Code::InvalidValue, "key".to_owned()));
    let elsewhere = f.fill("session-elsewhere", &[("key", text("one-workspace"))]).await;
    assert_eq!(code(elsewhere), (Code::InvalidValue, "key".to_owned()));
    let global = f.fill("session-elsewhere", &[("key", text("everywhere"))]).await;
    assert_eq!(global.unwrap(), Status::NoWindow);
    assert!(matches!(f.fill("session-unbound", &[("note", text("a"))]).await, Err(Refusal::Failed(_))));
    assert!(matches!(f.fill("session-forged", &[("note", text("a"))]).await, Err(Refusal::Failed(_))));
    let log = f.host.log();
    assert!(log.contains("audit=uiactions session=session-abcd1234 workspace=w1 screen=probe.form verb=prefill fields=body"), "{log}");
    assert!(!log.contains(STORED) && !log.contains("run --with") && !log.contains("claude #1234"), "{log}");
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uia_e17_a_lock_forgets_what_waits_and_no_draft_is_published_after_one() {
    let f = fixture().await;
    let watch = f.watch("w1");
    assert_eq!(f.fill(SESSION, &[("note", text("a"))]).await.unwrap(), Status::Delivered);
    f.host.core.vault.lock();
    assert!(f.taken(&watch).is_none(), "a draft waited through a lock");
    assert_eq!(code(f.fill(SESSION, &[("note", text("a"))]).await).0, Code::VaultLocked);
    f.host.core.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    // The vault locks between the checks and the delivery, and may open again before it.
    for note in ["lock", "relock"] {
        assert_eq!(code(f.fill(SESSION, &[("note", text(note))]).await).0, Code::VaultLocked, "{note}");
        assert!(f.taken(&watch).is_none(), "{note}");
        f.host.core.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    }
    f.host.stop().await;
}

impl Fixture {
    /// The vault state of the next event that waits, and the one the status gives now.
    fn stamped(&self, watch: &Watch) -> [(String, u64); 2] {
        let event = self.taken(watch).unwrap();
        let event = event.event.as_option().unwrap();
        let now = self.host.core.vault.snapshot();
        [(event.vault_incarnation.clone(), event.vault_revision), (now.incarnation, now.revision)]
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_request_is_stamped_before_it_is_read_and_never_by_a_locked_vault() {
    let f = fixture().await;
    let vault = f.host.core.vault.clone();
    let open = vault.snapshot();
    let waiting = || UiEvent {
        request_id: "r1".to_owned(),
        result_id: String::new(),
        session_id: SESSION.to_owned(),
        session_label: String::new(),
        screen: "probe.form",
        title: "Probe",
        target: Target::default(),
        view: None,
        load: Load::OnClick,
        opened_by_session: false,
        expires_at: std::time::UNIX_EPOCH,
        draft: Vec::new(),
        action: None,
    };
    // A lock while the request is read: the answer keeps the state from before it.
    let answered = stamped(&vault, || {
        vault.lock();
        Some(waiting())
    })
    .unwrap();
    assert_eq!((answered.vault_incarnation, answered.vault_revision), (open.incarnation, open.revision));
    // The state has moved and the request is still there, as before the guards have run.
    assert!(stamped(&vault, || Some(waiting())).is_none());
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_carries_the_vault_state_it_was_handed_over_in() {
    let f = fixture().await;
    let watch = f.watch("w1");
    let open = || f.ui.service.open(SESSION, "secrets.list", Target::default(), None);
    let mut seen = Vec::new();
    // A draft, which is bound to its unlock, and an open, which is not.
    assert_eq!(f.fill(SESSION, &[("note", text("a"))]).await.unwrap(), Status::Delivered);
    let [carried, now] = f.stamped(&watch);
    assert_eq!(carried, now);
    seen.push(carried);
    f.host.core.vault.lock();
    assert_eq!(open().await.unwrap(), Status::Delivered);
    let [carried, now] = f.stamped(&watch);
    assert_eq!(carried, now);
    seen.push(carried);
    f.host.core.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    assert_eq!(open().await.unwrap(), Status::Delivered);
    let [carried, now] = f.stamped(&watch);
    assert_eq!(carried, now);
    seen.push(carried);
    // One incarnation, and each lock and unlock is a state of its own.
    assert!(!seen[0].0.is_empty() && seen.iter().all(|(incarnation, _)| *incarnation == seen[0].0), "{seen:?}");
    assert!(seen[0].1 < seen[1].1 && seen[1].1 < seen[2].1, "{seen:?}");
    f.host.stop().await;
}

fn screens(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn event(id: &str) -> pb::WatchResponse {
    let mut response = pb::WatchResponse::default();
    response.event.get_or_insert_default().request_id = id.to_owned();
    response
}

fn ids(watchers: &Watchers, watch: &Watch) -> Vec<String> {
    std::iter::from_fn(|| watchers.take(watch.id())).map(|response| response.event.as_option().unwrap().request_id.clone()).collect()
}

#[test]
fn uia_e12_one_event_goes_to_the_newest_window_of_the_workspace() {
    let watchers = Arc::new(Watchers::default());
    let offer = |id: &str| watchers.offer("w1", "a.b", event(id));
    assert_eq!(offer("none"), Delivery::NoWindow);
    let older = watchers.watch("w1".to_owned(), screens(&["a.b"]));
    let other = watchers.watch("w2".to_owned(), screens(&["a.b"]));
    let newer = watchers.watch("w1".to_owned(), screens(&["a.b"]));
    assert_eq!(offer("first"), Delivery::Delivered);
    assert_eq!((ids(&watchers, &older), ids(&watchers, &newer), ids(&watchers, &other)), (vec![], vec!["first".to_owned()], vec![]));
    // A window that went away leaves the one before it.
    drop(newer);
    assert_eq!(offer("second"), Delivery::Delivered);
    assert_eq!(ids(&watchers, &older), ["second"]);
    // The newest is asked alone, also when an older one could draw the screen.
    let blind = watchers.watch("w1".to_owned(), screens(&["c.d"]));
    assert_eq!(offer("third"), Delivery::NotSupported);
    assert!(ids(&watchers, &older).is_empty());
    drop((blind, older));
    assert_eq!(offer("fourth"), Delivery::NoWindow);
}

#[test]
fn what_waits_is_bounded_and_forgotten() {
    let watchers = Arc::new(Watchers::default());
    let watch = watchers.watch("w1".to_owned(), screens(&["a.b"]));
    for index in 0..=WORKSPACE_LIMIT {
        watchers.offer("w1", "a.b", event(&index.to_string()));
    }
    let waiting = ids(&watchers, &watch);
    assert_eq!((waiting.len(), waiting[0].as_str()), (WORKSPACE_LIMIT, "1"));
    watchers.offer("w1", "a.b", event("kept"));
    watchers.forget();
    assert!(ids(&watchers, &watch).is_empty());
}

#[tokio::test]
async fn a_window_that_waits_is_woken_by_the_event() {
    let watchers = Arc::new(Watchers::default());
    let watch = watchers.watch("w1".to_owned(), screens(&["a.b"]));
    let (next, offered) = tokio::join!(watch.next(), async { watchers.offer("w1", "a.b", event("woken")) });
    assert_eq!((next.event.as_option().unwrap().request_id.as_str(), offered), ("woken", Delivery::Delivered));
}
