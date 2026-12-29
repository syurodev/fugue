//! The service over a real store and real directories, all temporary.

use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_proto::generated::fugue::workspace::v1 as pb;
use fugue_rpc::{ConnectionId, ShutdownHandle};
use fugue_storage::Store;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use super::*;
use crate::events::Subscription;
use crate::state::ClientKind;

mod effective_keys;
mod gate;
mod hang;
mod memory;
mod retry;
mod sessions;
mod shutdown;

use self::gate::Hang;

/// Only ends a test that would hang.
pub(super) const BOUND: Duration = Duration::from_secs(30);

/// The version of a file, as the model names it.
pub(super) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) struct Fixture {
    pub(super) dir: PathBuf,
    pub(super) state: Arc<HostState>,
    pub(super) hub: Arc<EventHub>,
    pub(super) store: Arc<Store>,
    pub(super) host: Arc<WorkspaceHost>,
    /// The workspaces whose policy changed.
    pub(super) policy: Arc<Mutex<Vec<String>>>,
    pub(super) hang: Arc<Hang>,
}

impl Fixture {
    pub(super) fn new(name: &str) -> Self {
        Self::waiting(name, WAIT)
    }

    /// [`Fixture::new`] whose callers wait `wait` for the files of a workspace.
    pub(super) fn waiting(name: &str, wait: Duration) -> Self {
        let dir = std::env::temp_dir().join(format!("fugue-hostd-ws-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for sub in ["data", "home", "run", "repo"] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
        }
        let dir = fs::canonicalize(dir).unwrap();
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
        let store = Arc::new(Store::open(&dir.join("data"), &SystemClock, &*ids).unwrap());
        let hub = EventHub::new("test".to_owned());
        let (handle, _rx) = ShutdownHandle::new();
        let state = HostState::new(handle, Arc::clone(&hub));
        let policy = Arc::new(Mutex::new(Vec::new()));
        let told = Arc::clone(&policy);
        let hang = Arc::new(Hang::default());
        let (touched, sealed) = (Arc::clone(&hang), Arc::clone(&hang));
        let setup = Setup {
            fugue_home: None,
            user_home: dir.join("home"),
            data_dir: dir.join("data"),
            runtime_dir: dir.join("run"),
            private_dirs: vec![dir.join("repo/kept")],
            clock,
            ids,
            wait,
            probe: Arc::new(move |id| touched.touched(id)),
            policy_changed: Arc::new(move |id| {
                sealed.policy_changed();
                lock(&told).push(id.to_owned());
            }),
        };
        let host = WorkspaceHost::open(setup, Arc::clone(&store), Arc::clone(&hub), Arc::clone(&state), |_, _| {}).unwrap();
        Self { dir, state, hub, store, host, policy, hang }
    }

    pub(super) fn connect(&self, conn: u64) -> Caller {
        let id = ConnectionId(conn);
        self.state.open_conn(id);
        self.state.begin_hello(id).unwrap();
        self.state.lease_hello(id, ClientKind::App).unwrap();
        Caller { conn: id, kind: ClientKind::App }
    }

    pub(super) fn close(&self, caller: Caller) {
        self.state.release_conn(caller.conn);
        self.host.connection_closed(caller.conn);
    }

    pub(super) fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    pub(super) fn config_path(&self, id: &str) -> PathBuf {
        self.host.model.paths().config_path(id)
    }

    pub(super) async fn create(&self, caller: Caller) -> pb::Workspace {
        let request = pb::CreateWorkspaceRequest { name: "w".to_owned(), ..Default::default() };
        let response = Arc::clone(&self.host).create(caller, request).await.unwrap();
        response.workspace.as_option().unwrap().clone()
    }

    pub(super) async fn get(&self, caller: Caller, id: &str) -> RpcResult<pb::Workspace> {
        let request = pb::GetWorkspaceRequest { id: id.to_owned(), ..Default::default() };
        let response = Arc::clone(&self.host).get(caller, request).await?;
        Ok(response.workspace.as_option().unwrap().clone())
    }

    /// A workspace whose root `repo` is [`Fixture::repo`].
    pub(super) async fn with_repo(&self, caller: Caller) -> pb::Workspace {
        let created = self.create(caller).await;
        self.add_root(caller, &created, "repo", self.repo()).await.unwrap()
    }

    pub(super) async fn add_root(&self, caller: Caller, of: &pb::Workspace, name: &str, path: PathBuf) -> RpcResult<pb::Workspace> {
        let request = pb::AddRootRequest {
            id: of.id.clone(),
            name: name.to_owned(),
            path: path.to_str().unwrap().to_owned(),
            access: "rw".to_owned(),
            expected_hash: of.config_hash.clone(),
            ..Default::default()
        };
        let response = Arc::clone(&self.host).add_root(caller, request).await?;
        Ok(response.workspace.as_option().unwrap().clone())
    }

    async fn confirm(&self, caller: Caller, id: &str, hash: &str) -> RpcResult<pb::Workspace> {
        let request = pb::ConfirmWorkspaceConfigRequest { id: id.to_owned(), expected_hash: hash.to_owned(), ..Default::default() };
        let response = Arc::clone(&self.host).confirm(caller, request).await?;
        Ok(response.workspace.as_option().unwrap().clone())
    }

    fn update(&self, caller: Caller, of: &pb::Workspace, raw: &str) -> impl std::future::Future<Output = RpcResult<()>> {
        let request = pb::UpdateWorkspaceConfigRequest {
            id: of.id.clone(),
            raw_toml: raw.as_bytes().to_vec(),
            expected_hash: of.config_hash.clone(),
            ..Default::default()
        };
        let host = Arc::clone(&self.host);
        async move { host.update(caller, request).await.map(drop) }
    }

    /// Edits `fugue.toml` as an editor outside Fugue would.
    fn edit(&self, id: &str, more: &str) {
        let path = self.config_path(id);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{text}\n{more}\n")).unwrap();
    }

    pub(super) async fn subscribe(&self, topic: &str) -> Subscription {
        let mut subscription = self.hub.subscribe(topic, None).await.unwrap();
        subscription.take_snapshot().unwrap();
        subscription
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub(super) async fn next(subscription: &mut Subscription) -> (&'static str, serde_json::Value) {
    let event = tokio::time::timeout(BOUND, subscription.next()).await.expect_none_elapsed();
    (event.kind, serde_json::from_slice(&event.payload).unwrap())
}

/// `expect` is denied in this workspace, in tests too.
trait Elapsed<T> {
    fn expect_none_elapsed(self) -> T;
}

impl<T> Elapsed<T> for Result<Option<T>, tokio::time::error::Elapsed> {
    fn expect_none_elapsed(self) -> T {
        self.unwrap().unwrap()
    }
}

#[tokio::test]
async fn a_confirmation_accepts_only_what_its_connection_was_shown() {
    let fx = Fixture::new("confirm");
    let (first, second) = (fx.connect(1), fx.connect(2));
    let created = fx.create(first).await;
    fx.edit(&created.id, "[policy]\nshell_allow = [\"make *\"]");

    let mut events = fx.subscribe(WORKSPACES).await;
    // Nothing was shown yet, whoever asks and however right the hash.
    // The host has read the edit and announced it, but sent nobody the changes.
    let effective = pb::GetEffectiveConfigRequest { id: created.id.clone(), ..Default::default() };
    Arc::clone(&fx.host).effective(first, effective).await.unwrap();
    let written = hash(&fs::read(fx.config_path(&created.id)).unwrap());
    let refused = fx.confirm(first, &created.id, &written).await.unwrap_err();
    assert_eq!(refused.message(), "workspace configuration requires confirmation");
    assert_eq!(crate::errors::reason(&refused), "workspace.config_unconfirmed");

    let pending = fx.get(first, &created.id).await.unwrap();
    assert!(pending.pending_policy_confirmation);
    assert_eq!(pending.policy_diff.len(), 1, "{:?}", pending.policy_diff);
    // What the user approves: the value in force and the one the file asks for.
    let diff = &pending.policy_diff[0];
    assert_eq!((diff.key.as_str(), diff.old_value.as_str(), diff.new_value.as_str()), ("policy.shell_allow", "[]", r#"["make *"]"#));
    // Shown to the first connection, not to the second.
    let refused = fx.confirm(second, &created.id, &pending.config_hash).await.unwrap_err();
    assert_eq!(refused.message(), "workspace configuration requires confirmation");

    // The file changes while the confirmation waits: the old answer is not for it.
    fx.edit(&created.id, "shell_ask = [\"rm *\"]");
    let refused = fx.confirm(first, &created.id, &pending.config_hash).await.unwrap_err();
    assert_eq!(refused.message(), "workspace configuration changed since it was reviewed");
    // No other change adopts the edit either, once the host has read it.
    let effective = pb::GetEffectiveConfigRequest { id: created.id.clone(), ..Default::default() };
    Arc::clone(&fx.host).effective(first, effective).await.unwrap();
    let current = hash(&fs::read(fx.config_path(&created.id)).unwrap());
    let edited = pb::Workspace { config_hash: current, ..pending.clone() };
    let refused = fx.add_root(first, &edited, "repo", fx.repo()).await.unwrap_err();
    assert_eq!(refused.message(), "workspace configuration requires confirmation");

    // Seen, then the file changes in a way that changes no policy: what was shown is of another file.
    let pending = fx.get(first, &created.id).await.unwrap();
    assert_eq!(pending.policy_diff.len(), 2);
    fx.edit(&created.id, "# later");
    let effective = pb::GetEffectiveConfigRequest { id: created.id.clone(), ..Default::default() };
    Arc::clone(&fx.host).effective(first, effective).await.unwrap();
    let later = hash(&fs::read(fx.config_path(&created.id)).unwrap());
    let refused = fx.confirm(first, &created.id, &later).await.unwrap_err();
    assert_eq!(refused.message(), "workspace configuration requires confirmation");

    let pending = fx.get(first, &created.id).await.unwrap();
    let confirmed = fx.confirm(first, &created.id, &pending.config_hash).await.unwrap();
    assert!(!confirmed.pending_policy_confirmation);
    let mut kinds: Vec<&str> =
        std::iter::from_fn(|| futures::FutureExt::now_or_never(events.next()).flatten()).map(|event| event.kind).collect();
    assert_eq!(kinds.pop(), Some("confirmed"));
    assert!(!kinds.is_empty() && kinds.iter().all(|kind| *kind == "pending_confirmation"), "{kinds:?}");
    assert_eq!(lock(&fx.policy).as_slice(), std::slice::from_ref(&created.id));
}

#[tokio::test]
async fn what_a_connection_was_shown_goes_with_it() {
    let fx = Fixture::new("shown");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    fx.edit(&created.id, "[policy]\napproval_mode = \"ask\"");
    let pending = fx.get(caller, &created.id).await.unwrap();
    assert!(!fx.host.shown(caller.conn, &created.id, &pending.config_hash).is_empty());

    fx.close(caller);
    assert!(fx.host.shown(caller.conn, &created.id, &pending.config_hash).is_empty());
    // An answer that is made after the connection closed is not remembered.
    let _ = fx.get(caller, &created.id).await;
    assert!(lock(&fx.host.shown).is_empty());
}

#[tokio::test]
async fn of_two_changes_of_one_workspace_one_wins() {
    let fx = Fixture::new("race");
    let (first, second) = (fx.connect(1), fx.connect(2));
    let created = fx.create(first).await;
    let text = fs::read_to_string(fx.config_path(&created.id)).unwrap();
    let one = fx.update(first, &created, &format!("{text}\n[policy]\napproval_mode = \"ask\"\n"));
    let other = fx.update(second, &created, &format!("{text}\n[policy]\nsandbox_profile = \"read-only\"\n"));

    let (one, other) = tokio::join!(one, other);

    let lost = match (one, other) {
        (Ok(()), Err(lost)) | (Err(lost), Ok(())) => lost,
        both => panic!("{both:?}"),
    };
    assert_eq!(lost.message(), "workspace configuration changed since it was reviewed");
}

#[tokio::test]
async fn a_change_is_made_and_announced_though_the_caller_went_away() {
    let fx = Fixture::new("gone");
    let caller = fx.connect(1);
    let mut events = fx.subscribe(WORKSPACES).await;
    // The ID of a new workspace is not known beforehand: the storage thread is what waits.
    let (reached, stopped) = oneshot::channel();
    let (release, released) = mpsc::channel::<()>();
    let store = Arc::clone(&fx.store);
    let holder = tokio::spawn(async move {
        store
            .call(move |_| {
                let _told = reached.send(());
                let _released = released.recv();
                Ok(())
            })
            .await
    });
    stopped.await.unwrap();
    let request = pb::CreateWorkspaceRequest { name: "w".to_owned(), ..Default::default() };
    let mut call = Box::pin(Arc::clone(&fx.host).create(caller, request));
    // Its thread is started, and cannot end while the storage thread waits.
    assert!(futures::poll!(&mut call).is_pending());
    drop(call);
    drop(release);
    holder.await.unwrap().unwrap();

    let (kind, summary) = next(&mut events).await;
    assert_eq!((kind, &summary["name"]), ("created", &serde_json::json!("w")));
    let listed = Arc::clone(&fx.host).list(caller, Default::default()).await.unwrap();
    assert_eq!(listed.workspaces.len(), 1);
}

#[tokio::test]
async fn the_events_and_the_snapshot_name_no_path() {
    let fx = Fixture::new("events");
    let caller = fx.connect(1);
    let mut events = fx.subscribe(WORKSPACES).await;
    let created = fx.create(caller).await;
    let (kind, summary) = next(&mut events).await;
    assert_eq!(kind, "created");
    assert_eq!(
        summary,
        serde_json::json!({"id": created.id, "name": "w", "missing_roots": [], "config_revision": 1, "pending_policy_confirmation": false})
    );
    let mut late = fx.hub.subscribe(WORKSPACES, None).await.unwrap();
    let (snapshot, _) = late.take_snapshot().unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&snapshot).unwrap(), serde_json::json!([summary]));
    assert!(fx.hub.is_app_only(WORKSPACE_FILES));
    assert!(!fx.hub.is_app_only(WORKSPACES));
}

#[tokio::test]
async fn a_root_that_is_a_link_to_the_host_is_refused() {
    let fx = Fixture::new("widen");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    for (at, target) in ["data", "home/Fugue"].iter().enumerate() {
        let link = fx.dir.join(format!("link{at}"));
        symlink(fx.dir.join(target), &link).unwrap();
        let refused = fx.add_root(caller, &created, "sneak", link).await.unwrap_err();
        assert_eq!(refused.message(), "workspace path is not allowed", "{target}");
    }
}

#[tokio::test]
async fn a_deleted_workspace_is_announced_and_gone() {
    let fx = Fixture::new("delete");
    let caller = fx.connect(1);
    let workspace = fx.with_repo(caller).await;
    let mut events = fx.subscribe(WORKSPACES).await;
    let request = pb::DeleteWorkspaceRequest {
        id: workspace.id.clone(),
        expected_hash: workspace.config_hash.clone(),
        confirm_name: "w".to_owned(),
        ..Default::default()
    };
    Arc::clone(&fx.host).delete(caller, request).await.unwrap();
    assert_eq!(next(&mut events).await.0, "deleted");
    assert_eq!(fx.get(caller, &workspace.id).await.unwrap_err().message(), "workspace was not found");
    assert!(fx.repo().is_dir());
}

#[tokio::test]
async fn a_patch_is_applied_once_for_one_command() {
    let fx = Fixture::new("patch");
    let caller = fx.connect(1);
    let created = fx.create(caller).await;
    let request = |command: &str, mode: &str| {
        let patch: pb::ConfigPatch = serde_json::from_value(serde_json::json!({
            "dottedKey": "policy.approval_mode", "op": "CONFIG_PATCH_OP_SET", "value": mode
        }))
        .unwrap();
        pb::PatchWorkspaceConfigRequest {
            command_id: command.to_owned(),
            workspace_id: created.id.clone(),
            expected_hash: created.config_hash.clone(),
            patches: vec![patch],
            ..Default::default()
        }
    };
    let first = Arc::clone(&fx.host).patch(caller, request("c1", "ask")).await.unwrap();
    // The hash is stale by now: only the memory of the command answers.
    let again = Arc::clone(&fx.host).patch(caller, request("c1", "ask")).await.unwrap();
    assert_eq!(first.workspace.as_option(), again.workspace.as_option());
    // Also after a later change, whose bytes are not put beside the older hash.
    let mut later = request("c3", "auto");
    later.expected_hash = first.workspace.config_hash.clone();
    Arc::clone(&fx.host).patch(caller, later).await.unwrap();
    let replayed = Arc::clone(&fx.host).patch(caller, request("c1", "ask")).await.unwrap();
    assert_eq!(first.workspace.as_option(), replayed.workspace.as_option());
    let other = Arc::clone(&fx.host).patch(caller, request("c1", "auto")).await.unwrap_err();
    assert_eq!(other.message(), "command_id was already used for a different command");
    let stale = Arc::clone(&fx.host).patch(caller, request("c2", "auto")).await.unwrap_err();
    assert_eq!(stale.message(), "workspace configuration changed since it was reviewed");
}
