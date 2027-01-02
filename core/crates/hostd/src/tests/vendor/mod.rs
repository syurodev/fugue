//! The vendor runtime over a real store, vault and transcript service, with the fake vendor of
//! `fake.rs`.

mod account_checks;
mod account_homes;
mod accounts;
mod activity;
mod agent_reports;
mod approval_controls;
mod approval_delivery;
mod approval_ends;
mod approval_secrets;
mod approvals;
mod attachments;
mod checkout;
mod command_lists;
mod compact;
mod composer;
mod controls;
mod cut_off;
mod delivery;
mod dropped;
mod end;
mod fake;
mod fake_controls;
mod fake_events;
mod faults;
mod fitting;
mod gate;
mod group;
mod group_guards;
mod held;
mod listings;
mod log_load;
mod once;
mod order;
mod own_turns;
mod peers;
mod real_cli;
mod references;
mod resume;
mod send_now;
mod served;
mod session_checks;
mod session_close;
mod session_confirm;
mod session_db_history;
mod session_end;
mod session_fakes;
mod session_groups;
mod session_heavy;
mod session_limits;
mod session_memory;
mod session_memory_refused;
mod session_reads;
mod session_tools;
mod session_views;
mod snapshots;
mod spaces;
mod steer;
mod stop;
mod subagent_asks;
mod subagent_stops;
mod turns;

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{IdGenerator, OsRandom, Sequence, UuidV7};
use fugue_platform::redact::Secret;
use fugue_process::ProcessHost;
use fugue_secretstore::{Scope, SecretStore};
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendor_contract::{AccountVendor, Accounts};
use fugue_vendorstore::{Config, RecordedEvent, VendorStore};
use fugue_workspace::RootSpec;

use super::*;
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;
use crate::services::interaction::Approvals;
use crate::services::sessiontools::Bridge;
use crate::services::transcript::{Masker, Ports as TranscriptPorts, Protected, Transcripts};
use fake::{FakeAdapter, Vendor};
use held::HeldSnapshots;
use spaces::Spaces;

const KEYRING: &str = include_str!("../../../../../../internal/vault/testdata/keyring-cheap.json");
const PASSWORD: &str = "master-pw";
/// A value the secret store holds, which must never leave the host.
const SECRET: &str = "hunter2-stored-token";
/// The vendor's own name for a conversation.
const HANDLE: &str = "0197a3b0-0000-7000-8000-00000000abcd";

struct Data {
    dir: PathBuf,
    store: Arc<Store>,
    vault: Vault,
    workspace: String,
}

impl Data {
    async fn new() -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-hostd-vs-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["", "data", "home", "repo", "run"] {
            fs::DirBuilder::new().mode(0o700).recursive(true).create(dir.join(sub)).unwrap();
        }
        let store = Arc::new(Store::open(&dir.join("data"), &SystemClock, &Sequence::new("host")).unwrap());
        store
            .call(|conn| {
                conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                    .map_err(|err| db_error("seed the keyring", err))
            })
            .await
            .unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let keyring = SqlKeyringStore::new(Arc::clone(&store));
        let vault = Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::clone(&clock)).unwrap();
        vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
        let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::clone(&clock), Arc::new(Sequence::new("secret")));
        secrets.put(Scope::global(), "token", "", Secret::new(SECRET.as_bytes().to_vec())).await.unwrap();
        let spaces = Arc::new(spaces::model(&dir));
        let repo = RootSpec { name: "repo".to_owned(), path: dir.join("repo").to_string_lossy().into_owned(), access: "rw".to_owned() };
        let workspace = store.call(move |conn| Ok(spaces.create(conn, "w", &[repo]).map(|created| created.id))).await.unwrap().unwrap();
        Self { dir, store, vault, workspace }
    }
}

/// Ends what keeps the files of a test's host open once the host is gone.
struct Forgotten(Arc<EventHub>);

impl Drop for Forgotten {
    fn drop(&mut self) {
        self.0.forget_topics();
    }
}

/// One host over `data`; a second one over the same data is a restart.
struct Host {
    data: Data,
    vendor: Arc<Vendor>,
    snapshots: Arc<HeldSnapshots>,
    accounts: Arc<Accounts>,
    processes: ProcessHost,
    transcripts: Arc<Transcripts>,
    hub: Arc<EventHub>,
    service: Arc<VendorSessions>,
    logger: Arc<HostLogger>,
    /// Set for a host that serves approvals; the others refuse every request.
    approvals: Option<Arc<Approvals>>,
    /// Its hub, and those of the dead hosts before it: the actor of a crashed one must find its
    /// topics for as long as the test runs, or a failed publish makes it write again.
    forgotten: Vec<Forgotten>,
}

/// What a test changes in the host.
#[derive(Default)]
struct Parts {
    /// The approvals in place of the refusal.
    asking: bool,
    relay: Option<Arc<dyn RequestRelay>>,
    no_bridge: bool,
}

impl Host {
    async fn start() -> Self {
        Self::over(Data::new().await, Arc::default()).await
    }

    async fn over(data: Data, vendor: Arc<Vendor>) -> Self {
        Self::build(data, vendor, Parts::default()).await
    }

    /// A host with the approvals in place of the refusal.
    async fn asking() -> Self {
        Self::with(Parts { asking: true, ..Parts::default() }).await
    }

    async fn with(parts: Parts) -> Self {
        Self::build(Data::new().await, Arc::default(), parts).await
    }

    async fn build(data: Data, vendor: Arc<Vendor>, parts: Parts) -> Self {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let records =
            VendorStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::clone(&clock), Arc::new(OsRandom), Config::default())
                .unwrap();
        let hub = EventHub::new("boot".to_owned());
        let logger = Arc::new(HostLogger::open(&data.dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Info).unwrap());
        let secrets = SecretStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::clone(&clock), Arc::new(Sequence::new("read")));
        let mask = Arc::new(Protected::new(secrets));
        let ports = TranscriptPorts {
            store: records,
            vault: data.vault.clone(),
            mask: Arc::clone(&mask) as Arc<dyn Masker>,
            clock: Arc::clone(&clock),
            hub: Arc::clone(&hub),
            logger: Arc::clone(&logger),
        };
        let transcripts = Transcripts::open(ports).await.unwrap();
        let snapshots = Arc::new(HeldSnapshots::default());
        let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
        let processes = ProcessHost::new(std::env::var_os("PATH").unwrap_or_default(), |_| {});
        let claude = AccountVendor { name: "claude".to_owned(), direct_quota: true };
        let accounts = Arc::new(Accounts::new(Arc::clone(&clock), &[claude]));
        let approvals = parts.asking.then(|| approvals::open(&data, &hub, &logger, mask));
        let relay = parts.relay.unwrap_or_else(|| approvals.as_ref().map_or_else(|| Arc::new(RefuseAll) as _, Approvals::relay));
        let bridge = Bridge { binary: "/fugue/fugue-mcp-bridge".to_owned(), socket: "/fugue/host.sock".to_owned() };
        let spaces =
            Arc::new(Spaces { vendor: Arc::clone(&vendor), model: Arc::new(spaces::model(&data.dir)), store: Arc::clone(&data.store) });
        let homes = Homes::new(Arc::clone(&spaces) as _, data.dir.join("data"), Some(data.dir.join("home")));
        let ports = Ports {
            vault: data.vault.clone(),
            transcripts: Arc::clone(&transcripts),
            hub: Arc::clone(&hub),
            logger: Arc::clone(&logger),
            adapter: Arc::new(FakeAdapter(Arc::clone(&vendor))),
            workspaces: spaces,
            homes,
            ids,
            snapshots: Arc::clone(&snapshots) as Arc<dyn TurnSnapshots>,
            relay,
            accounts: Arc::clone(&accounts),
            processes: processes.clone(),
            bridge: (!parts.no_bridge).then_some(bridge),
            crash_point: None,
        };
        let service = VendorSessions::open(ports).await.unwrap();
        let forgotten = vec![Forgotten(Arc::clone(&hub))];
        Self { data, vendor, snapshots, accounts, processes, transcripts, hub, service, logger, approvals, forgotten }
    }

    /// The host goes without a word, as after a crash, and another one starts over its data.
    async fn restart(self) -> Self {
        let Self { data, vendor, transcripts, service, forgotten, .. } = self;
        drop((service, transcripts));
        let mut next = Self::over(data, vendor).await;
        next.forgotten.extend(forgotten);
        next
    }

    /// A crash and a new host with a vendor of its own. The old vendor is returned and must be
    /// held: its output ending would let the dead host's actor go on writing.
    async fn crashed(self) -> (Self, Arc<Vendor>) {
        let Self { data, vendor, transcripts, service, forgotten, .. } = self;
        drop((service, transcripts));
        let mut next = Self::over(data, Arc::default()).await;
        next.forgotten.extend(forgotten);
        (next, vendor)
    }

    /// The vendor reports the handle a resume needs.
    async fn report_handle(&self, session: &str) {
        let init = fugue_vendor_contract::Init { session_id: HANDLE.to_owned(), ..Default::default() };
        self.vendor.emit(fugue_vendor_contract::Observation { init: Some(init), ..Default::default() });
        let stored = async {
            while self.transcripts.records().snapshot(session).await.unwrap().resume_handle != HANDLE {
                tokio::task::yield_now().await;
            }
        };
        // Reached only when the actor is gone: the failure says why, where a loop would hang.
        assert!(tokio::time::timeout(Duration::from_secs(30), stored).await.is_ok(), "no handle stored; log={}", self.log());
    }

    fn target(&self) -> ops::Target {
        ops::Target { workspace_id: self.data.workspace.clone(), root_name: String::new(), profile: start::Profile::default() }
    }

    async fn session(&self) -> String {
        self.service.start_command("start-1", "claude", self.target()).await.unwrap().session_id
    }

    async fn send(&self, command: &str, session: &str, text: &str) -> Result<(), failure::Failed> {
        let message = ops::Message { session_id: session.to_owned(), text: text.to_owned(), attachments: Vec::new(), files: Vec::new() };
        self.service.send_command(command, message).await
    }

    async fn journal(&self, session: &str) -> Vec<RecordedEvent> {
        self.transcripts.records().events_since(session, 0, 1000).await.unwrap()
    }

    /// Waits until the journal holds an event `matching`, woken by the session's topic.
    async fn until(&self, session: &str, matching: impl Fn(&RecordedEvent) -> bool) -> RecordedEvent {
        let mut topic = self.hub.subscribe(&format!("transcript:{session}"), None).await.unwrap();
        loop {
            if let Some(found) = self.journal(session).await.into_iter().find(|event| matching(event)) {
                return found;
            }
            let woken = tokio::time::timeout(Duration::from_secs(30), topic.next()).await;
            if woken.is_err() {
                let seen: Vec<_> = self.journal(session).await.into_iter().map(|event| (event.kind, event.metadata.state)).collect();
                panic!("the event never came; journal={seen:?} log={}", self.log());
            }
        }
    }

    fn log(&self) -> String {
        let logs = self.data.dir.join("data/logs");
        let mut text = String::new();
        for entry in fs::read_dir(logs).unwrap() {
            text.push_str(&fs::read_to_string(entry.unwrap().path()).unwrap());
        }
        text
    }

    async fn state(&self, session: &str) -> String {
        self.transcripts.records().snapshot(session).await.unwrap().state
    }

    async fn stop(self) {
        self.service.close(Duration::from_secs(10)).await;
        let Self { data, transcripts, .. } = self;
        transcripts.close(Duration::from_secs(5)).await.unwrap();
        data.store.close(Duration::from_secs(5)).await.unwrap();
        let _ = fs::remove_dir_all(data.dir);
    }
}

/// Stops the paused clock from moving by itself while a store thread is at work: only the test
/// advances it. Dropping the returned sender ends the guard.
fn freeze_time() -> std::sync::mpsc::Sender<()> {
    tokio::time::pause();
    let (hold, held) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || held.recv());
    hold
}

fn completed(turn: &str) -> fugue_vendor_contract::Observation {
    let end = fugue_vendor_contract::TurnEnd { turn_id: turn.to_owned(), outcome: "completed".to_owned(), ..Default::default() };
    fugue_vendor_contract::Observation { turn_end: Some(end), ..Default::default() }
}

/// Lets every task that can run do so; with a single-threaded runtime that is all of them.
async fn run_others() {
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
}

/// An event of `kind`.
fn of(kind: &'static str) -> impl Fn(&RecordedEvent) -> bool {
    move |event| event.kind == kind
}
