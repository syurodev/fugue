//! The facts that already wait are stored together (FUG-668). What a commit is, is read from the
//! database file itself: its change counter goes up by one for each write transaction.

use std::path::Path;
use std::sync::Mutex;

use fugue_transcript::{Content, Item, Kind, Metadata, ToolCallContent, ToolCallMetadata};
use fugue_vault::sealing::MAX_SESSION_PAYLOAD_TOTAL_BYTES;
use fugue_vendor_contract::{Observation, Partial, ServerRequest, Update};
use fugue_vendorstore::StoredItem;

use super::approvals::permission;
use super::*;
use crate::services::vendor::start;

/// The write transactions committed so far: SQLite's file change counter.
fn commits(host: &Host) -> u32 {
    change_counter(&host.data.dir.join("data").join(fugue_storage::DB_FILE_NAME))
}

fn change_counter(database: &Path) -> u32 {
    let header = fs::read(database).unwrap();
    u32::from_be_bytes(header[24..28].try_into().unwrap())
}

fn call(session: &str, id: &str, status: &str, revision: u64, input: &str) -> Item {
    Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: "turn-1".to_owned(),
        kind: Kind::ToolCall,
        revision,
        metadata: Some(Metadata::ToolCall(ToolCallMetadata {
            tool_name: "Bash".to_owned(),
            status: status.to_owned(),
            ..Default::default()
        })),
        content: Some(Content::ToolCall(ToolCallContent { input: input.to_owned(), ..Default::default() })),
        ..Default::default()
    }
}

fn started(session: &str, id: &str) -> Observation {
    Observation { records: vec![call(session, id, "running", 0, "ls")], ..Default::default() }
}

fn finished(session: &str, id: &str) -> Observation {
    let update = Update { before: call(session, id, "running", 0, "ls"), after: call(session, id, "succeeded", 1, "ls -a") };
    Observation { updates: vec![update], ..Default::default() }
}

fn live_text(id: &str, text: &str) -> Observation {
    let partial = Partial { item_id: id.to_owned(), kind: Kind::AssistantMessage, text: Arc::new(text.to_owned()) };
    Observation { partial: Some(partial), ..Default::default() }
}

/// A session with `turn-1` running, and the sequence its journal is at.
async fn running() -> (Host, String, i64) {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let at = last(&host, &session).await;
    (host, session, at)
}

async fn last(host: &Host, session: &str) -> i64 {
    host.transcripts.records().snapshot(session).await.unwrap().last_sequence
}

// Not `until`, which reads the first thousand events only.
async fn reaches(host: &Host, session: &str, sequence: i64) {
    let reached = async {
        while last(host, session).await < sequence {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), reached).await.unwrap();
}

async fn items(host: &Host, session: &str) -> Vec<StoredItem> {
    host.transcripts.records().transcript(session, 0, 1000).await.unwrap()
}

async fn calls(host: &Host, session: &str) -> Vec<(String, String)> {
    let items = items(host, session).await;
    items.into_iter().filter(|item| item.kind == "tool_call").map(|item| (item.id, item.metadata.status)).collect()
}

/// What one run of the same observations left and told.
#[derive(Debug, PartialEq)]
struct Seen {
    rows: Vec<(String, String, String, i64, i64, String, String)>,
    journal: Vec<(i64, String, String)>,
    published: Vec<Vec<u8>>,
}

/// Twenty calls, each started and finished, with live text between; `apart` waits for each fact to
/// be stored before the next is said.
async fn twenty_calls(apart: bool) -> (Seen, u32) {
    let (host, session, at) = running().await;
    let mut topic = host.hub.subscribe(&format!("transcript:{session}"), None).await.unwrap();
    let before = commits(&host);
    let mut expected = at;
    for i in 0..20 {
        let id = format!("call-{i}");
        // Text of a call whose state already waits is stale, and ends no group.
        for observation in [started(&session, &id), live_text(&id, "so far"), finished(&session, &id)] {
            let stores = observation.partial.is_none();
            host.vendor.emit(observation);
            expected += i64::from(stores);
            if apart && stores {
                reaches(&host, &session, expected).await;
            }
        }
    }
    reaches(&host, &session, expected).await;
    let taken = commits(&host) - before;
    let mut published = Vec::new();
    while published.len() < 40 {
        let event = tokio::time::timeout(Duration::from_secs(30), topic.next()).await.unwrap().unwrap();
        published.push(event.payload.to_vec());
    }
    let mut rows = Vec::new();
    for item in items(&host, &session).await.into_iter().filter(|item| item.kind == "tool_call") {
        let content = host.transcripts.records().open_payload(&session, &item.payload_id).await.unwrap();
        let content = String::from_utf8_lossy(content.reveal()).into_owned();
        let metadata = format!("{:?}", item.metadata);
        rows.push((item.id, item.turn_id, item.turn_origin, item.sequence, item.revision, metadata, content));
    }
    let journal = host.journal(&session).await.into_iter().filter(|event| event.sequence > at).map(|event| {
        let mut metadata = event.metadata;
        // The payload identifiers are drawn at random.
        metadata.content_id.clear();
        (event.sequence, event.kind, format!("{metadata:?}"))
    });
    let seen = Seen { rows, journal: journal.collect(), published };
    host.stop().await;
    (seen, taken)
}

// One thread, here and below: the actor runs only once the test waits, so all that was said waits.
#[tokio::test]
async fn waiting_facts_share_a_commit_and_leave_what_one_by_one_leaves() {
    let (one_by_one, apart) = twenty_calls(true).await;
    let (together, grouped) = twenty_calls(false).await;
    assert_eq!(apart, 40, "a commit for each fact");
    // Thirty-two changes to a commit, so forty take two.
    assert_eq!(grouped, 2);
    assert_eq!(together.rows.len(), 20);
    assert_eq!(together, one_by_one);
}

#[tokio::test]
async fn a_fact_alone_is_stored_at_once() {
    let (host, session, at) = running().await;
    let before = commits(&host);
    host.vendor.emit(started(&session, "call-1"));
    // Nothing else is ever said: a wait for company would not end.
    reaches(&host, &session, at + 1).await;
    assert_eq!(commits(&host) - before, 1);
    host.stop().await;
}

#[tokio::test]
async fn live_text_of_a_later_item_waits_for_what_was_said_before_it() {
    let (host, session, at) = running().await;
    let before = commits(&host);
    host.vendor.emit(started(&session, "call-0"));
    host.vendor.emit(live_text("text", "so far"));
    host.vendor.emit(started(&session, "call-1"));
    reaches(&host, &session, at + 2).await;
    assert_eq!(commits(&host) - before, 2, "the first call is stored before the text is shown");
    host.stop().await;
}

#[tokio::test]
async fn a_group_takes_no_more_content_than_its_bound() {
    let (host, session, at) = running().await;
    let before = commits(&host);
    let large = "x".repeat(400 << 10);
    for i in 0..6 {
        let item = call(&session, &format!("call-{i}"), "running", 0, &large);
        host.vendor.emit(Observation { records: vec![item], ..Default::default() });
    }
    reaches(&host, &session, at + 6).await;
    assert_eq!(commits(&host) - before, 2, "a group closes once it holds a mebibyte");
    host.stop().await;
}

#[tokio::test]
async fn a_failure_in_the_middle_of_a_group_stores_none_of_it() {
    let (host, session, _) = running().await;
    let trigger = "CREATE TEMP TRIGGER refused BEFORE INSERT ON vendor_transcript_items WHEN NEW.item_id='call-3'
                   BEGIN SELECT RAISE(ABORT, 'refused'); END";
    run_sql(&host, trigger.to_owned()).await;
    for i in 0..6 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    host.until(&session, of("VendorSessionClosed")).await;
    // As a failed single write: the actor ends, and what it could not store is nowhere.
    assert!(calls(&host, &session).await.is_empty());
    let told = host.journal(&session).await;
    assert!(!told.iter().any(|event| event.metadata.item_id.starts_with("call-")), "{told:?}");
    assert!(host.log().contains("operation=record_item"), "{}", host.log());
    host.stop().await;
}

#[tokio::test]
async fn an_update_of_a_call_never_stored_leaves_the_rest_of_its_group() {
    let (host, session, at) = running().await;
    host.vendor.emit(started(&session, "call-1"));
    host.vendor.emit(finished(&session, "never"));
    host.vendor.emit(finished(&session, "call-1"));
    host.vendor.emit(started(&session, "call-2"));
    reaches(&host, &session, at + 3).await;
    let stored = calls(&host, &session).await;
    assert_eq!(stored, [("call-1".to_owned(), "succeeded".to_owned()), ("call-2".to_owned(), "running".to_owned())]);
    assert!(host.log().contains("vendor item update skipped"));
    assert_eq!(host.state(&session).await, "running");
    host.stop().await;
}

async fn payload_bytes(host: &Host, session: &str) -> i64 {
    let query = format!("SELECT payload_bytes FROM vendor_sessions WHERE session_id='{session}'");
    let read = host
        .data
        .store
        .call(move |conn| conn.query_row(&query, [], |row| row.get::<_, i64>(0)).map_err(|err| db_error("read the total", err)));
    read.await.unwrap()
}

#[tokio::test]
async fn the_payload_limit_in_the_middle_of_a_group_keeps_what_fits() {
    let (host, session, at) = running().await;
    let before = payload_bytes(&host, &session).await;
    host.vendor.emit(started(&session, "call-0"));
    reaches(&host, &session, at + 1).await;
    let one = payload_bytes(&host, &session).await - before;
    // Room for two more and a half.
    let full = MAX_SESSION_PAYLOAD_TOTAL_BYTES as i64 - one * 5 / 2;
    run_sql(&host, format!("UPDATE vendor_sessions SET payload_bytes={full} WHERE session_id='{session}'")).await;
    for i in 1..6 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    assert_eq!((ended.metadata.outcome.as_str(), ended.metadata.failure_code.as_str()), ("failed", "storage"));
    host.until(&session, of("VendorSessionClosed")).await;
    let stored: Vec<_> = calls(&host, &session).await.into_iter().map(|(id, _)| id).collect();
    assert_eq!(stored, ["call-0", "call-1", "call-2"]);
    host.stop().await;
}

#[tokio::test]
async fn a_vault_lock_in_the_middle_of_a_group_drops_what_would_be_sealed() {
    let (host, session, at) = running().await;
    let (entered, holding) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    // The storage thread is held, so the group is made ready unlocked and committed locked.
    let store = Arc::clone(&host.data.store);
    let held = tokio::spawn(async move {
        store
            .call(move |_| {
                let _ = entered.send(());
                let _ = released.recv();
                Ok(())
            })
            .await
    });
    holding.await.unwrap();
    for i in 0..4 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    run_others().await;
    host.data.vault.lock();
    release.send(()).unwrap();
    held.await.unwrap().unwrap();
    reaches(&host, &session, at + 4).await;
    let stored = items(&host, &session).await.into_iter().filter(|item| item.kind == "tool_call");
    let stored: Vec<_> = stored.map(|item| item.payload_id).collect();
    assert_eq!(stored, ["", "", "", ""], "stored without content");
    assert!(!host.log().contains("persistence failure"), "{}", host.log());
    host.stop().await;
}

/// Notes how many writes the database had taken when a request reaches the user.
struct Counting {
    database: PathBuf,
    seen: Arc<Mutex<Vec<u32>>>,
}

impl RequestRelay for Counting {
    fn relay(&self, _asking: ports::Asking) {
        self.seen.lock().unwrap().push(change_counter(&self.database));
    }

    fn cancel_request(&self, _session_id: &str, _request_id: &str) {}
    fn cancel_turn(&self, _session_id: &str, _turn_id: &str) {}
    fn withdraw_turn(&self, _session_id: &str, _turn_id: &str) {}
    fn end_session(&self, _session_id: &str) {}
    fn shutdown(&self) {}
}

#[tokio::test]
async fn a_request_and_a_turn_end_follow_what_was_said_before_them() {
    let data = Data::new().await;
    let asked = Arc::default();
    let relay = Counting { database: data.dir.join("data").join(fugue_storage::DB_FILE_NAME), seen: Arc::clone(&asked) };
    let host = Host::build(data, Arc::default(), Parts { relay: Some(Arc::new(relay)), ..Parts::default() }).await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    let at = last(&host, &session).await;
    let before = commits(&host);
    for i in 0..5 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    let request: ServerRequest = permission("request-1", "turn-1");
    host.vendor.emit(Observation { server_request: Some(request), ..Default::default() });
    host.vendor.emit(started(&session, "call-5"));
    host.vendor.emit(completed("turn-1"));
    let ended = host.until(&session, of("VendorTurnEnded")).await;
    // The one write of the five that came before it.
    assert_eq!(*asked.lock().unwrap(), [before + 1], "what was said before the request is stored when it is asked");
    let calls = items(&host, &session).await.into_iter().filter(|item| item.kind == "tool_call");
    let sequences: Vec<_> = calls.map(|item| item.sequence).collect();
    assert_eq!(sequences, (at + 1..=at + 6).collect::<Vec<_>>());
    assert!(ended.sequence > at + 6);
    host.stop().await;
}

#[tokio::test]
async fn a_user_action_goes_through_while_the_vendor_floods() {
    let (host, session, at) = running().await;
    for i in 0..1500 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    let message = ops::Message { session_id: session.clone(), text: "and this".to_owned(), attachments: Vec::new() };
    host.service.steer_command("steer-1", message).await.unwrap();
    reaches(&host, &session, at + 1501).await;
    let journal = host.transcripts.records().events_since(&session, at + 1400, 1000).await.unwrap();
    let steered = journal.iter().any(|event| event.metadata.item_kind == "user_message");
    assert!(!steered, "the message waited behind the whole flood");
    host.stop().await;
}

#[tokio::test]
async fn a_close_during_a_flood_leaves_no_call_running() {
    let (host, session, _) = running().await;
    for i in 0..500 {
        host.vendor.emit(started(&session, &format!("call-{i}")));
    }
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert_eq!(host.state(&session).await, "closed");
    let stored = calls(&host, &session).await;
    assert!(stored.iter().all(|(_, status)| status == "unknown"), "{stored:?}");
    host.stop().await;
}

async fn resumed(host: &Host, session: &str, command: &str) -> Result<(), failure::Failed> {
    let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
    host.service.resume_command(command, session, target).await.map(drop)
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_group_and_a_crash_no_call_of_an_earlier_run_stays_running() {
    let (host, session, at) = running().await;
    host.report_handle(&session).await;
    let at = at.max(last(&host, &session).await);
    for i in 0..3 {
        host.vendor.emit(started(&session, &format!("old-{i}")));
    }
    reaches(&host, &session, at + 3).await;

    let (host, _dead) = host.crashed().await;
    assert_eq!(calls(&host, &session).await.len(), 3, "a stored group outlives the host");
    resumed(&host, &session, "resume-1").await.unwrap();
    assert!(calls(&host, &session).await.iter().all(|(_, status)| status == "unknown"));

    // What the resume settled is not read again: put back behind the host's back, it stays.
    let back = "UPDATE vendor_transcript_items SET metadata=json_set(metadata,'$.status','running'), revision=revision+1
                WHERE item_id='old-0'";
    run_sql(&host, back.to_owned()).await;
    // This vendor's turns must not take the names of the old one's.
    host.vendor.turns.store(1, Ordering::SeqCst);
    host.send("send-2", &session, "again").await.unwrap();
    let at = last(&host, &session).await;
    let mut new = call(&session, "new-0", "running", 0, "ls");
    "turn-2".clone_into(&mut new.turn_id);
    host.vendor.emit(Observation { records: vec![new], ..Default::default() });
    reaches(&host, &session, at + 1).await;
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    let stored = calls(&host, &session).await;
    let status = |id: &str| stored.iter().find(|(of, _)| of == id).unwrap().1.clone();
    assert_eq!((status("new-0").as_str(), status("old-0").as_str()), ("unknown", "running"));
    host.stop().await;
}

async fn run_sql(host: &Host, sql: String) {
    let ran = host.data.store.call(move |conn| conn.execute(&sql, []).map_err(|err| db_error("arrange the case", err)));
    ran.await.unwrap();
}
