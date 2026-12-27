use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock, SystemClock};
use fugue_platform::errcode::Code;
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::transcript::v1 as pb;
use fugue_rpc::{decode_message, encode_message, RpcMessage};
use fugue_secretstore::{Scope, SecretStore};
use fugue_storage::{db_error, Store};
use fugue_transcript::{Kind, Redactor, RowItem, ViewKind};
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::{Config, Event as StoreEvent, Item, ItemMetadata, Session, VendorStore};

use super::content;
use super::encode::encode;
use super::*;
use crate::config::LogLevel;
use crate::events::EventHub;

const DEADLINE: Duration = Duration::from_secs(10);
/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");
const PASSWORD: &str = "master-pw";

/// Masks one value, as the redactor over the secret store masks what it holds.
struct Mask;

impl Redactor for Mask {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.contains("hunter2") {
            Cow::Owned(text.replace("hunter2", "[redacted]"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

impl Masker for Mask {
    fn generation(&self) -> u64 {
        1
    }
}

impl Transcripts {
    async fn snapshot_of(self: Arc<Self>, session: &str) -> (pb::TranscriptSnapshot, u64) {
        let mut subscription = self.hub.subscribe(&format!("transcript:{session}"), None).await.unwrap();
        let (state, at) = subscription.take_snapshot().unwrap();
        (decode_message::<pb::TranscriptSnapshot>(&state).unwrap(), at)
    }
}

struct Host {
    dir: PathBuf,
    service: Arc<Transcripts>,
    vault: Vault,
    store: Arc<Store>,
}

impl Host {
    async fn start() -> Self {
        Self::start_with(None, None).await
    }

    /// The host with `fixed` as its masker, or else the redactor over the secret store, which
    /// holds `value`, when one is given.
    async fn start_with(value: Option<&str>, fixed: Option<Arc<dyn Masker>>) -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-tx-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        store
            .call(|conn| {
                conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                    .map_err(|err| db_error("seed the keyring", err))
            })
            .await
            .unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
        let keyring = SqlKeyringStore::new(Arc::clone(&store));
        let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::clone(&clock)).unwrap();
        vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
        let records =
            VendorStore::new(Arc::clone(&store), vault.clone(), Arc::clone(&clock), Arc::new(OsRandom), Config::default()).unwrap();
        let session = Session {
            id: "s".to_owned(),
            vendor: "claude".to_owned(),
            account_id: "account".to_owned(),
            role: "lead".to_owned(),
            state: "starting".to_owned(),
            ..Session::default()
        };
        records.create_session(session).await.unwrap();
        let hub = EventHub::new("boot".to_owned());
        let logger = Arc::new(HostLogger::open(&dir, fugue_rpc::current_euid().unwrap(), LogLevel::Info).unwrap());
        let mask: Arc<dyn Masker> = match value {
            None => fixed.unwrap_or_else(|| Arc::new(Mask)),
            Some(value) => {
                let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::clone(&clock), Arc::new(Sequence::new("secret")));
                secrets.put(Scope::global(), "token", "", Secret::new(value.as_bytes().to_vec())).await.unwrap();
                Arc::new(Protected::new(secrets))
            }
        };
        let ports = Ports { store: records, vault: vault.clone(), mask, clock, hub, logger };
        let service = Transcripts::open(ports).await.unwrap();
        Self { dir, service, vault, store }
    }

    /// Stores one item through the write path.
    async fn item(&self, expected: i64, id: &str, kind: Kind, json: &str) -> i64 {
        let content = content::decode(kind, json.as_bytes()).unwrap().unwrap();
        let item = Item {
            id: id.to_owned(),
            turn_id: "t".to_owned(),
            kind: kind.as_str().to_owned(),
            content: Some(Secret::new(encode(&content).into_bytes())),
            metadata: match kind {
                Kind::ToolCall => ItemMetadata { tool: "Bash".to_owned(), status: "succeeded".to_owned(), ..ItemMetadata::default() },
                _ => ItemMetadata::default(),
            },
            ..Item::default()
        };
        let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
        self.service.store.append("s", expected, event).await.unwrap()
    }

    async fn turn(&self) -> i64 {
        let event = StoreEvent { turn_id: "t".to_owned(), ..StoreEvent::new("VendorTurnStarted") };
        let at = self.service.store.snapshot("s").await.unwrap().last_sequence;
        self.service.store.append("s", at, event).await.unwrap()
    }

    async fn stop(self) {
        self.service.close(DEADLINE).await.unwrap();
        self.vault.shutdown(DEADLINE).await.unwrap();
        self.store.close(DEADLINE).await.unwrap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn holds(message: &impl RpcMessage, needle: &str) -> bool {
    encode_message(message).windows(needle.len()).any(|window| window == needle.as_bytes())
}

fn rows_request() -> pb::TranscriptRowsRequest {
    pb::TranscriptRowsRequest { session_id: "s".to_owned(), ..Default::default() }
}

/// A command whose stored input writes the secret with a JSON escape, which the stored redaction
/// cannot see and the row projection decodes.
const ESCAPED: &str = r#"{"Title":"Bash","Input":"{\"command\":\"echo \\u0068unter2\"}","Output":"token hunter2"}"#;

#[tokio::test]
async fn a_secret_written_with_an_escape_never_leaves_the_host() {
    let host = Host::start().await;
    let at = host.turn().await;
    host.item(at, "call", Kind::ToolCall, ESCAPED).await;
    let rows = host.service.rows(&rows_request()).await.unwrap();
    assert!(holds(&rows, "[redacted]"), "the command reached the row");
    assert!(!holds(&rows, "hunter2"));
    let detail = host.service.item_detail("s", "call", true).await.unwrap();
    assert!(holds(&detail, "[redacted]"));
    assert!(!holds(&detail, "hunter2"));
    let runs = host.service.subagents("s", 0).await.unwrap();
    assert!(!holds(&runs, "hunter2"));
    host.stop().await;
}

/// The host ended while a command and a background subagent ran and could not prove that they are
/// gone, so the store keeps them running. A session without a process shows neither so (FUG-665).
#[tokio::test]
async fn a_session_without_a_process_shows_nothing_as_running() {
    let host = Host::start().await;
    let mut at = host.turn().await;
    for (id, kind, task) in [("call", Kind::ToolCall, ""), ("run", Kind::Subagent, "task")] {
        let metadata = ItemMetadata {
            tool: "Bash".to_owned(),
            status: "running".to_owned(),
            task_id: task.to_owned(),
            background: kind == Kind::Subagent,
            ..Default::default()
        };
        let item = Item { id: id.to_owned(), turn_id: "t".to_owned(), kind: kind.as_str().to_owned(), metadata, ..Item::default() };
        at =
            host.service.store.append("s", at, StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") }).await.unwrap();
    }
    let read = async |fallback| {
        let rows = host.service.rows(&rows_request()).await.unwrap();
        let running = rows.items.iter().filter(|item| item.spec.as_option().is_some_and(|spec| spec.running)).count();
        let groups = rows.rows.iter().filter(|row| row.group.as_option().is_some_and(|group| group.running)).count();
        let runs = host.service.subagents("s", fallback).await.unwrap();
        (running, groups, runs.active_count)
    };
    assert_eq!(read(0).await, (2, 1, 1));
    for (event, state, proof) in [("VendorSessionStateChanged", "detached", ""), ("VendorSessionClosed", "closed", "unknown")] {
        let change = StoreEvent { state: state.to_owned(), stop_proof: proof.to_owned(), ..StoreEvent::new(event) };
        at = host.service.store.append("s", at, change).await.unwrap();
        assert_eq!(read(1).await, (0, 0, 0), "{state}");
        let inside =
            pb::TranscriptSubagentRowsRequest { session_id: "s".to_owned(), subagent_item_id: "run".to_owned(), ..Default::default() };
        let inside = host.service.subagent_rows(&inside).await.unwrap();
        assert!(!inside.rows.iter().any(|row| row.active), "{state}");
    }
    // The store is not written: only the proof of the stop settles the runs.
    let stored = host.service.store.stored_item("s", "call").await.unwrap();
    assert_eq!(stored.metadata.status, "running");
    host.stop().await;
}

#[tokio::test]
async fn a_locked_vault_gives_metadata_only() {
    let host = Host::start().await;
    let at = host.turn().await;
    let at = host.item(at, "said", Kind::AssistantMessage, r#"{"Text":"the plan"}"#).await;
    host.item(at, "call", Kind::ToolCall, r#"{"Title":"Bash","Input":"ls","Output":"listing"}"#).await;
    let open = host.service.rows(&rows_request()).await.unwrap();
    assert!(holds(&open, "the plan"));
    let (snapshot, _) = host.service.clone().snapshot_of("s").await;
    assert!(!snapshot.content_locked);

    host.vault.lock();
    let locked = host.service.rows(&rows_request()).await.unwrap();
    assert_eq!(locked.items.len(), open.items.len());
    assert!(!holds(&locked, "the plan") && !holds(&locked, "listing"));
    let page = host.service.page("s", 0, 0).await.unwrap();
    assert!(page.entries.iter().all(|entry| entry.content_locked));
    assert!(!holds(&page, "the plan") && !holds(&page, "listing"));
    let item = host.service.item("s", "said").await.unwrap();
    assert!(!holds(&item, "the plan"));
    let detail = host.service.item_detail("s", "call", false).await.unwrap();
    assert!(detail.content_locked && !holds(&detail, "listing"));
    let (snapshot, _) = host.service.clone().snapshot_of("s").await;
    assert!(snapshot.content_locked && !holds(&snapshot, "the plan"));
    let image = host.service.remote_image("s", "https://example.com/a.png").await.map(drop).unwrap_err();
    assert_eq!(image.code(), Code::VendorVaultLocked);
    host.stop().await;
}

/// A value no detector knows by its shape: only the secret store does.
const STORED: &str = "plum-orchard-seven";

#[tokio::test]
async fn a_stored_value_is_masked_from_the_first_read_after_each_unlock() {
    let host = Host::start_with(Some(STORED), None).await;
    let at = host.turn().await;
    host.item(at, "said", Kind::AssistantMessage, &format!(r#"{{"Text":"the value is {STORED}, said"}}"#)).await;
    for _ in 0..2 {
        let page = host.service.page("s", 0, 0).await.unwrap();
        assert!(holds(&page, "the value is ") && !holds(&page, STORED) && !holds(&page, "[withheld]"));
        host.vault.lock();
        assert!(!holds(&host.service.page("s", 0, 0).await.unwrap(), "the value is "));
        host.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    }
    host.stop().await;
}

#[tokio::test]
async fn nothing_is_shown_before_the_protected_values_are_read() {
    let host = Host::start().await;
    let secrets = || {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        SecretStore::new(Arc::clone(&host.store), host.vault.clone(), clock, Arc::new(Sequence::new("secret")))
    };
    secrets().put(Scope::global(), "token", "", Secret::new(STORED.as_bytes().to_vec())).await.unwrap();
    let mask = Protected::new(secrets());
    assert_eq!(mask.redact(STORED), "[withheld]");
    let before = mask.generation();
    mask.ready().await.unwrap();
    assert!(!mask.redact(STORED).contains(STORED) && mask.redact("plain") == "plain");
    assert_ne!(mask.generation(), before, "what was withheld is stale");

    // Locked: the values are dropped and nothing protected is left to leak.
    let held = mask.generation();
    host.vault.lock();
    assert_ne!(mask.generation(), held);
    assert_eq!(mask.redact("plain"), "plain");
    host.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert_eq!(mask.redact("plain"), "[withheld]");

    host.store
        .call(|conn| {
            conn.execute("ALTER TABLE secret_records RENAME TO secret_records_gone", [])
                .map_err(|err| db_error("break the secret records", err))
        })
        .await
        .unwrap();
    assert!(mask.ready().await.is_err());
    assert_eq!(mask.redact("plain"), "[withheld]");
    host.stop().await;
}

#[tokio::test]
async fn refusals_carry_the_go_codes() {
    let host = Host::start().await;
    assert_eq!(host.service.page("none", 0, 0).await.unwrap_err().code(), Code::TranscriptSessionNotFound);
    assert_eq!(host.service.page("s", -1, 0).await.unwrap_err().code(), Code::InvalidArgument);
    assert_eq!(host.service.item("s", "none").await.unwrap_err().code(), Code::TranscriptItemNotFound);
    let image = host.service.remote_image("s", "https://example.com/a.png").await.map(drop).unwrap_err();
    assert_eq!(image.code(), Code::ImageRemoteNotInSession);
    let request = pb::TranscriptRowsRequest { turn_of_sequence: 9, ..rows_request() };
    assert_eq!(host.service.rows(&request).await.unwrap_err().code(), Code::TranscriptItemNotFound);
    host.stop().await;
}

#[tokio::test]
async fn a_lock_takes_the_text_back_from_queued_events() {
    let host = Host::start().await;
    let service = Arc::clone(&host.service);
    let hub = Arc::clone(&service.hub);
    let mut durable = hub.subscribe("transcript:s", None).await.unwrap();
    let mut deltas = hub.subscribe("transcript-delta:s", None).await.unwrap();
    let at = host.turn().await;
    service.publish_committed("s", at).await.unwrap();
    assert_eq!(durable.next().await.unwrap().kind, topics::STATE_EVENT);

    service.stream_item("s", "said", 0, ViewKind::Text, Kind::AssistantMessage, "a draft with hunter2");
    let delta = deltas.next().await.unwrap();
    let delta = decode_message::<pb::TranscriptDelta>(&delta.payload).unwrap();
    assert_eq!(delta.view.text, "a draft with [redacted]");
    let rows = service.rows(&rows_request()).await.unwrap();
    assert!(holds(&rows, "a draft with [redacted]"), "the live item is a row");

    let content = fugue_transcript::Content::AssistantMessage(fugue_transcript::AssistantMessageContent { text: "final".to_owned() });
    let item = fugue_transcript::Item {
        id: "said".to_owned(),
        session_id: "s".to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::AssistantMessage,
        content: Some(content),
        metadata: Some(fugue_transcript::Metadata::AssistantMessage(Default::default())),
        ..Default::default()
    };
    service.record_item("s", at, &item, b"{}").await.unwrap();
    let again = service.store.snapshot("s").await.unwrap().last_sequence;
    let next = fugue_transcript::Item { revision: 1, ..item.clone() };
    service.update_item("s", again, &item, &next, b"{}").await.unwrap();
    // Queued while unlocked, sent after the lock.
    host.vault.lock();
    let event = durable.next().await.unwrap();
    let event = decode_message::<pb::TranscriptItemEvent>(&event.payload).unwrap();
    assert_eq!(event.item_id, "said");
    assert!(!event.view.is_set());
    // An update is announced with the sequence of its own commit.
    let update = decode_message::<pb::TranscriptItemEvent>(&durable.next().await.unwrap().payload).unwrap();
    assert_eq!(update.sequence, u64::try_from(again + 1).unwrap());
    assert!(update.sequence > event.sequence);

    let mut late = hub.subscribe("transcript-delta:s", None).await.unwrap();
    let (state, _) = late.take_snapshot().unwrap();
    let state = decode_message::<pb::TranscriptDeltaSnapshot>(&state).unwrap();
    assert!(state.content_locked && state.items.is_empty());

    service.unregister_session("s");
    assert!(durable.next().await.is_none() && durable.resync_required());
    host.stop().await;
}

#[path = "transcript_lock.rs"]
mod lock;

#[test]
fn content_is_written_as_go_writes_it() {
    let stored = r#"{"Text":"a \u003cb\u003e \u0026 \u2028","Attachments":null}"#;
    let content = content::decode(Kind::UserMessage, stored.as_bytes()).unwrap().unwrap();
    assert_eq!(encode(&content), stored);
    let notice = r#"{"Text":"x","Hook":"h","ExitCode":0}"#;
    let content = content::decode(Kind::Notice, notice.as_bytes()).unwrap().unwrap();
    assert_eq!(encode(&content), notice);
    for diff in [r#"{"Files":[],"Skipped":1}"#, r#"{"Files":null,"Skipped":0}"#] {
        let content = content::decode(Kind::TurnDiff, diff.as_bytes()).unwrap().unwrap();
        assert_eq!(encode(&content), diff);
    }
    assert!(content::decode(Kind::UserMessage, br#"{"Text":1}"#).is_err());
}

#[path = "transcript_values.rs"]
mod values;

/// The message `id` of turn `t`, stored with `status`.
async fn message(host: &Host, expected: i64, id: &str, status: &str) -> i64 {
    let content = content::decode(Kind::UserMessage, br#"{"Text":"more"}"#).unwrap().unwrap();
    let metadata = ItemMetadata { origin: "user".to_owned(), status: status.to_owned(), ..ItemMetadata::default() };
    let item = Item {
        id: id.to_owned(),
        turn_id: "t".to_owned(),
        kind: Kind::UserMessage.as_str().to_owned(),
        content: Some(Secret::new(encode(&content).into_bytes())),
        metadata,
        ..Item::default()
    };
    let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
    host.service.store.append("s", expected, event).await.unwrap()
}

/// The ids of the items a rows answer draws, in row order, each with its sequence and its chips.
fn drawn(response: &pb::TranscriptRowsResponse) -> Vec<(String, u64, Vec<String>)> {
    let item = |id: &str| {
        let item = response.items.iter().find(|item| item.item_id == id).unwrap();
        let chips = item.spec.as_option().map(|spec| spec.chips.iter().map(|chip| chip.label.clone()).collect());
        (id.to_owned(), item.sequence, chips.unwrap_or_default())
    };
    response.rows.iter().filter(|row| !row.item_id.is_empty()).map(|row| item(&row.item_id)).collect()
}

#[tokio::test]
async fn a_waiting_message_is_drawn_last_until_it_has_its_place() {
    let host = Host::start().await;
    host.service.register_session("s").unwrap();
    let at = host.turn().await;
    let at = message(&host, at, "asked", "").await;
    // Said before the message is stored, as the actor says it.
    host.service.set_waiting("s", vec!["sent".to_owned()]);
    let at = message(&host, at, "sent", "awaiting_vendor").await;
    let at = host.item(at, "answer", Kind::AssistantMessage, r#"{"Text":"the story"}"#).await;
    let answer = u64::try_from(at).unwrap();
    let waiting = ("sent".to_owned(), 0, vec!["Waiting".to_owned()]);
    let rows = host.service.rows(&rows_request()).await.unwrap();
    assert_eq!(drawn(&rows)[1..], [("answer".to_owned(), answer, vec![]), waiting.clone()]);
    let again = host.service.rows(&pb::TranscriptRowsRequest { from_sequence: answer, ..rows_request() }).await.unwrap();
    assert_eq!(drawn(&again), drawn(&rows));

    let mut moved = StoreEvent { moves: true, ..StoreEvent::new("TranscriptItemUpdated") };
    let stored = host.service.store.stored_item("s", "sent").await.unwrap();
    let metadata = ItemMetadata { status: String::new(), ..stored.metadata };
    let (id, turn_id, kind, revision) = (stored.id, stored.turn_id, stored.kind, stored.revision);
    moved.item = Some(Item { metadata, id, turn_id, kind, revision, ..Item::default() });
    let at = host.service.store.append("s", at, moved).await.unwrap();
    let placed = host.service.rows(&rows_request()).await.unwrap();
    assert_eq!(drawn(&placed)[1..], [("answer".to_owned(), answer, vec![]), ("sent".to_owned(), u64::try_from(at).unwrap(), vec![])]);
    host.stop().await;
}
