//! A lock that lands while a response is being masked: nothing masked after it leaves.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::OnceLock;

use super::*;

/// What every text of the tests below carries.
const VALUE: &str = "hunter2";

/// Masks the value only on the second pass and only while unlocked, as a redactor whose values a
/// lock drops, and locks the vault on the first such pass after it is armed.
#[derive(Default)]
struct Tripwire {
    vault: OnceLock<Vault>,
    armed: AtomicBool,
}

impl Redactor for Tripwire {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

impl Masker for Tripwire {
    fn generation(&self) -> u64 {
        1
    }

    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let vault = self.vault.get().unwrap();
        if self.armed.swap(false, Ordering::AcqRel) {
            vault.lock();
        }
        if vault.snapshot().state == State::Unlocked && text.contains(VALUE) {
            Cow::Owned(text.replace(VALUE, "[redacted]"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

async fn unlock(vault: &Vault) {
    vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
}

async fn item(host: &Host, expected: i64, id: &str, kind: Kind, metadata: ItemMetadata, json: &str) -> i64 {
    let content = content::decode(kind, json.as_bytes()).unwrap().unwrap();
    let item = Item {
        id: id.to_owned(),
        turn_id: "t".to_owned(),
        kind: kind.as_str().to_owned(),
        content: Some(Secret::new(encode(&content).into_bytes())),
        metadata,
        ..Item::default()
    };
    let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
    host.service.store.append("s", expected, event).await.unwrap()
}

#[tokio::test]
async fn a_lock_during_the_masking_leaves_nothing_of_the_response() {
    let mask = Arc::new(Tripwire::default());
    let host = Host::start_with(None, Some(Arc::clone(&mask) as Arc<dyn Masker>)).await;
    assert!(mask.vault.set(host.vault.clone()).is_ok());
    let tool = |task: &str| ItemMetadata {
        tool: "Bash".to_owned(),
        status: "succeeded".to_owned(),
        task_id: task.to_owned(),
        ..ItemMetadata::default()
    };
    let run = ItemMetadata { status: "succeeded".to_owned(), task_id: "task".to_owned(), ..ItemMetadata::default() };
    let command = r#"{"Title":"Bash","Input":"{\"command\":\"cat hunter2\"}","Output":"hunter2"}"#;
    let agent = r#"{"Name":"hunter2 helper","Description":"read hunter2","Result":"read hunter2"}"#;
    let at = host.turn().await;
    let at = item(&host, at, "call", Kind::ToolCall, tool(""), command).await;
    let at = item(&host, at, "run", Kind::Subagent, run, agent).await;
    item(&host, at, "child", Kind::ToolCall, tool("task"), command).await;
    let subagent =
        pb::TranscriptSubagentRowsRequest { session_id: "s".to_owned(), subagent_item_id: "run".to_owned(), ..Default::default() };

    macro_rules! read_across_a_lock {
        ($read:expr) => {{
            let open = $read.await.unwrap();
            assert!(holds(&open, "[redacted]") && !holds(&open, VALUE));
            mask.armed.store(true, Ordering::Release);
            let locked = $read.await.unwrap();
            assert_eq!(host.vault.snapshot().state, State::Locked, "the lock landed during the read");
            assert!(!holds(&locked, VALUE));
            unlock(&host.vault).await;
        }};
    }
    read_across_a_lock!(host.service.rows(&rows_request()));
    read_across_a_lock!(host.service.subagents("s", 0));
    read_across_a_lock!(host.service.subagent_rows(&subagent));
    read_across_a_lock!(host.service.item_detail("s", "call", true));
    host.stop().await;
}

/// Stops the publisher inside its first masking until the test lets it go.
struct Held {
    entered: mpsc::Sender<()>,
    release: Mutex<Option<mpsc::Receiver<()>>>,
}

impl Redactor for Held {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if let Some(release) = self.release.lock().unwrap().take() {
            self.entered.send(()).unwrap();
            release.recv_timeout(DEADLINE).unwrap();
        }
        Cow::Borrowed(text)
    }
}

impl Masker for Held {
    fn generation(&self) -> u64 {
        1
    }
}

/// Text kept from a locked vault could be published by the flush after the next unlock.
#[tokio::test]
async fn live_text_that_arrives_while_locked_is_not_held() {
    let host = Host::start().await;
    host.vault.lock();
    host.service.stream_item("s", "said", 0, ViewKind::Text, Kind::AssistantMessage, "locked words");
    let live = host.service.live_of("s").unwrap();
    assert!(live.publisher().is_none() && live.views(host.service.mask.generation()).is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delta_masked_across_a_lock_and_an_unlock_never_lands() {
    let (entered, inside) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mask = Arc::new(Held { entered, release: Mutex::new(Some(gate)) });
    let host = Host::start_with(None, Some(mask)).await;
    host.service.stream_item("s", "said", 0, ViewKind::Text, Kind::AssistantMessage, "a draft");
    inside.recv_timeout(DEADLINE).unwrap();
    host.vault.lock();
    unlock(&host.vault).await;
    release.send(()).unwrap();
    // Waits for the publisher that the lock stopped.
    host.service.close(DEADLINE).await.unwrap();
    assert!(host.service.live_of("s").unwrap().views(1).is_empty());
    host.vault.shutdown(DEADLINE).await.unwrap();
    host.store.close(DEADLINE).await.unwrap();
    let _ = fs::remove_dir_all(&host.dir);
}

#[tokio::test]
async fn a_failed_read_of_the_values_stays_failed_when_a_one_time_value_is_added() {
    let host = Host::start().await;
    let secrets = SecretStore::new(Arc::clone(&host.store), host.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("secret")));
    let mask = Protected::new(secrets);
    host.store
        .call(|conn| {
            conn.execute("ALTER TABLE secret_records RENAME TO secret_records_gone", [])
                .map_err(|err| db_error("break the secret records", err))
        })
        .await
        .unwrap();
    // The read of the values queues behind a call that holds the database.
    let (entered, held) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let store = Arc::clone(&host.store);
    let blocker = std::thread::spawn(move || {
        store.call_blocking(DEADLINE, move |_| {
            entered.send(()).unwrap();
            gate.recv_timeout(DEADLINE).unwrap();
            Ok(())
        })
    });
    held.recv_timeout(DEADLINE).unwrap();
    let mut read = mask.ready();
    let first = std::future::poll_fn(|cx| std::task::Poll::Ready(read.as_mut().poll(cx))).await;
    assert!(first.is_pending());
    mask.values.add_ephemeral(Secret::new(b"one-time-value".to_vec()));
    release.send(()).unwrap();
    assert!(read.await.is_err(), "nothing was installed");
    assert_eq!(mask.redact("plain"), "[withheld]");
    blocker.join().unwrap().unwrap();
    host.stop().await;
}

/// Learns the value while a response is being masked, as after a secret is stored: once armed,
/// the first text that holds it goes out as it is, and it is masked from the next such text on.
#[derive(Default)]
struct Learns {
    armed: AtomicBool,
    known: AtomicBool,
    first: Mutex<Option<String>>,
    /// Never settles: each look finds another change.
    restless: AtomicBool,
    generation: AtomicU64,
}

impl Learns {
    fn forget(&self) {
        *self.first.lock().unwrap() = None;
        self.known.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.armed.store(true, Ordering::Release);
    }
}

impl Redactor for Learns {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !text.contains(VALUE) {
            return Cow::Borrowed(text);
        }
        if self.armed.load(Ordering::Acquire) {
            let mut first = self.first.lock().unwrap();
            if first.get_or_insert_with(|| text.to_owned()) == text {
                return Cow::Borrowed(text);
            }
            self.armed.store(false, Ordering::Release);
            self.known.store(true, Ordering::Release);
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
        match self.known.load(Ordering::Acquire) {
            true => Cow::Owned(text.replace(VALUE, "[redacted]")),
            false => Cow::Borrowed(text),
        }
    }
}

impl Masker for Learns {
    fn generation(&self) -> u64 {
        match self.restless.load(Ordering::Acquire) {
            true => self.generation.fetch_add(1, Ordering::AcqRel),
            false => self.generation.load(Ordering::Acquire),
        }
    }

    // The second mask of the row projection would hide what this test looks for.
    fn again<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

#[tokio::test]
async fn a_value_learned_during_a_read_leaves_nothing_masked_without_it() {
    let mask = Arc::new(Learns::default());
    let host = Host::start_with(None, Some(Arc::clone(&mask) as Arc<dyn Masker>)).await;
    let at = host.turn().await;
    let at = item(&host, at, "one", Kind::AssistantMessage, ItemMetadata::default(), r#"{"Text":"hunter2 one"}"#).await;
    let at = item(&host, at, "two", Kind::AssistantMessage, ItemMetadata::default(), r#"{"Text":"hunter2 two"}"#).await;
    // Open items are what a topic snapshot carries views of.
    let running = || ItemMetadata { tool: "Bash".to_owned(), status: "running".to_owned(), ..ItemMetadata::default() };
    let command = |output: &str| format!(r#"{{"Title":"Bash","Input":"ls","Output":"hunter2 {output}"}}"#);
    let at = item(&host, at, "three", Kind::ToolCall, running(), &command("three")).await;
    item(&host, at, "four", Kind::ToolCall, running(), &command("four")).await;

    macro_rules! read_while_learning {
        ($read:expr) => {{
            mask.forget();
            let response = $read.await;
            assert!(!mask.armed.load(Ordering::Acquire), "the value was learned during the read");
            assert!(holds(&response, "[redacted]") && !holds(&response, VALUE));
        }};
    }
    read_while_learning!(async { host.service.page("s", 0, 0).await.unwrap() });
    read_while_learning!(async { host.service.rows(&rows_request()).await.unwrap() });
    read_while_learning!(async { host.service.clone().snapshot_of("s").await.0 });

    mask.restless.store(true, Ordering::Release);
    assert_eq!(host.service.page("s", 0, 0).await.unwrap_err().code(), Code::Unavailable);
    assert_eq!(host.service.rows(&rows_request()).await.unwrap_err().code(), Code::Unavailable);
    host.stop().await;
}
