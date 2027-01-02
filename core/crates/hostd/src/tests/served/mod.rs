//! The secrets, vault and account services over the real socket. The vendor CLI is
//! `testdata/fake-claude.sh` in a directory of the test, and the host's environment is exactly
//! what is given here: nothing of this process's is passed on.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock, SystemClock};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_proto::generated::fugue::accounts::v1 as accountspb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::interaction::v1 as interactionpb;
use fugue_proto::generated::fugue::pulls::v1 as pullspb;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::ssh::v1 as sshpb;
use fugue_proto::generated::fugue::transcript::v1 as transcriptpb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_proto::generated::fugue::vendors::v1 as vendorspb;
use fugue_rpc::{BoundUnixServer, CallError, ShutdownHandle, UnixChannel, UnixServerBuilder};
use fugue_secretstore::SecretStore;
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::VendorStore;

use crate::config::LogLevel;
use crate::events::EventHub;
use crate::hooks::HostHooks;
use crate::log::HostLogger;
use crate::services::transcript::{Masker, Ports, Protected, Transcripts};
use crate::services::workitems::WorkItemHost;
use crate::services::workspace::{self, WorkspaceHost};
use crate::services::{accounts, appstate, interaction, memory, secrets, ssh, vault, vendor, Core};
use crate::state::HostState;

mod accounts_rpc;
mod approvals_rpc;
mod appstate_rpc;
mod attachment_rpc;
mod callers;
mod database_agent_tools;
mod database_rpc;
mod database_ui;
mod edges;
mod marks_rpc;
mod memory_events;
mod memory_reads;
mod memory_rpc;
mod named_rpc;
mod principal;
mod refusals;
mod secrets_rpc;
mod send_now_rpc;
mod session_tools;
mod shutdown;
mod ssh_rpc;
mod topics;
mod transcript_log;
mod ui;
mod ui_request;
mod ui_tools;
mod vault_rpc;
mod whole;
mod workitems_links;
mod workitems_rpc;
mod workspace_rpc;
pub(super) use workitems_links::plan as store_plan;

pub(super) const DEADLINE: Duration = Duration::from_secs(20);
/// The minimum-cost keyring of the Go host's tests, so that an unlock does not take long.
const KEYRING: &str = include_str!("../../../../../../internal/vault/testdata/keyring-cheap.json");
pub(super) const PASSWORD: &str = "master-pw";
const MAX_ANSWER: usize = 1 << 20;

/// How the host under test is made.
#[derive(Default)]
pub(super) struct Setup {
    /// Store the cheap keyring before the vault is opened.
    pub(super) keyring: bool,
    /// Leave `claude` out of the `PATH`.
    pub(super) no_cli: bool,
    /// A vault over this instead of the SQL keyring.
    pub(super) vault: Option<Vault>,
    /// Put `testdata/fake-gh.sh` on the `PATH`.
    pub(super) gh: bool,
}

pub(super) struct Host {
    dir: PathBuf,
    pub(super) core: Arc<Core>,
    pub(super) clock: Arc<FakeClock>,
    closed_hooks: Arc<AtomicU64>,
    closed_notify: Arc<tokio::sync::Notify>,
    socket: PathBuf,
    /// Every method the host under test routes.
    procedures: Vec<String>,
    shutdown: ShutdownHandle,
    server: Option<tokio::task::JoinHandle<()>>,
    pub(super) work_items: Arc<WorkItemHost>,
}

/// One connection to the host.
pub(super) struct Client(UnixChannel);

macro_rules! calls {
    ($($method:ident($request:ty) -> $response:ty = $procedure:literal;)+) => {
        impl Client {
            $(pub(super) async fn $method(&self, request: $request) -> Result<$response, CallError> {
                self.0.unary($procedure, request, Some(DEADLINE)).await
            })+
        }
    };
}

calls! {
    list_session_tree(vendorspb::ListSessionTreeRequest) -> vendorspb::ListSessionTreeResponse =
        "/fugue.vendors.v1.VendorService/ListSessionTree";
    list_session_pulls(pullspb::ListSessionPullsRequest) -> pullspb::ListSessionPullsResponse =
        "/fugue.pulls.v1.SessionPullService/ListSessionPulls";
    list_pending(interactionpb::ListPendingRequest) -> interactionpb::ListPendingResponse =
        "/fugue.interaction.v1.InteractionService/ListPending";
    answer(interactionpb::AnswerRequest) -> interactionpb::AnswerResponse = "/fugue.interaction.v1.InteractionService/Answer";
    hello(hostpb::HelloRequest) -> hostpb::HelloResponse = "/fugue.host.v1.HostService/Hello";
    vault_status(vaultpb::GetStatusRequest) -> vaultpb::GetStatusResponse = "/fugue.vault.v1.VaultService/GetStatus";
    setup(vaultpb::SetupRequest) -> vaultpb::SetupResponse = "/fugue.vault.v1.VaultService/Setup";
    unlock(vaultpb::UnlockRequest) -> vaultpb::UnlockResponse = "/fugue.vault.v1.VaultService/Unlock";
    recover(vaultpb::UnlockWithRecoveryRequest) -> vaultpb::UnlockWithRecoveryResponse = "/fugue.vault.v1.VaultService/UnlockWithRecovery";
    lock(vaultpb::LockRequest) -> vaultpb::LockResponse = "/fugue.vault.v1.VaultService/Lock";
    transcript_rows(transcriptpb::TranscriptRowsRequest) -> transcriptpb::TranscriptRowsResponse =
        "/fugue.transcript.v1.TranscriptService/TranscriptRows";
    save_ssh(sshpb::SaveRequest) -> sshpb::SaveResponse = "/fugue.ssh.v1.SshConfigService/Save";
    put_secret(secretspb::PutSecretRequest) -> secretspb::PutSecretResponse = "/fugue.secrets.v1.SecretService/PutSecret";
    list_secrets(secretspb::ListSecretsRequest) -> secretspb::ListSecretsResponse = "/fugue.secrets.v1.SecretService/ListSecrets";
    delete_secret(secretspb::DeleteSecretRequest) -> secretspb::DeleteSecretResponse = "/fugue.secrets.v1.SecretService/DeleteSecret";
    list_accounts(accountspb::ListAccountsRequest) -> accountspb::ListAccountsResponse = "/fugue.accounts.v1.AccountService/ListAccounts";
    check_accounts(accountspb::CheckAccountsRequest) -> accountspb::CheckAccountsResponse = "/fugue.accounts.v1.AccountService/CheckAccounts";
    start_login(accountspb::StartLoginRequest) -> accountspb::StartLoginResponse = "/fugue.accounts.v1.AccountService/StartLogin";
    cancel_login(accountspb::CancelLoginRequest) -> accountspb::CancelLoginResponse = "/fugue.accounts.v1.AccountService/CancelLogin";
    submit_code(accountspb::SubmitLoginCodeRequest) -> accountspb::SubmitLoginCodeResponse =
        "/fugue.accounts.v1.AccountService/SubmitLoginCode";
}

impl Host {
    pub(super) async fn start(setup: Setup) -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        // Short: the socket's path has a limit.
        let dir = std::env::temp_dir().join(format!("fgs-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for name in ["", "data", "home", "bin"] {
            fs::DirBuilder::new().mode(0o700).create(dir.join(name)).unwrap();
        }
        fs::write(dir.join("home/.fake-claude-home"), "").unwrap();
        if !setup.no_cli {
            symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/fake-claude.sh"), dir.join("bin/claude")).unwrap();
        }
        if setup.gh {
            symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/fake-gh.sh"), dir.join("bin/gh")).unwrap();
        }
        let store = Arc::new(Store::open(&dir.join("data"), &SystemClock, &Sequence::new("host")).unwrap());
        if setup.keyring {
            store
                .call(|conn| {
                    conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                        .map_err(|err| db_error("seed the keyring", err))
                })
                .await
                .unwrap();
        }
        // Stands still, so that a backoff does not pass while a test looks at it.
        let fake_clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
        let clock: Arc<dyn Clock> = Arc::clone(&fake_clock) as Arc<dyn Clock>;
        let keyring = SqlKeyringStore::new(Arc::clone(&store));
        let vault_of_host =
            setup.vault.unwrap_or_else(|| Vault::new(keyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::clone(&clock)).unwrap());
        let logger = Arc::new(HostLogger::open(&dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Debug).unwrap());
        let hub = EventHub::new("boot".to_owned());
        vault::register_topic(&hub, &vault_of_host).unwrap();
        let (shutdown, shutdown_seen) = ShutdownHandle::new();
        let state = HostState::new(shutdown.clone(), Arc::clone(&hub));
        // As the daemon does: a topic registered twice stops the start.
        crate::host_topic::register(&hub, &state).unwrap();

        let records =
            VendorStore::new(Arc::clone(&store), vault_of_host.clone(), Arc::clone(&clock), Arc::new(OsRandom), Default::default())
                .unwrap();
        let stored = SecretStore::new(Arc::clone(&store), vault_of_host.clone(), Arc::clone(&clock), Arc::new(Sequence::new("mask")));
        let redactor = Arc::new(Protected::new(stored));
        let mask: Arc<dyn Masker> = Arc::clone(&redactor) as Arc<dyn Masker>;
        let ports = Ports {
            store: records,
            vault: vault_of_host.clone(),
            mask,
            clock: Arc::clone(&clock),
            hub: Arc::clone(&hub),
            logger: Arc::clone(&logger),
        };
        let transcripts = Transcripts::open(ports).await.unwrap();
        let secrets = secrets::open(&store, &vault_of_host, &hub, &logger, transcripts.mask()).unwrap();
        let env = [("PATH", "bin"), ("HOME", "home")];
        let env: Vec<(OsString, OsString)> = env.map(|(name, at)| (name.into(), dir.join(at).into_os_string())).into();
        let ports = accounts::Ports {
            state: Arc::clone(&state),
            hub: Arc::clone(&hub),
            logger: Arc::clone(&logger),
            redactor: transcripts.mask(),
            env: env.clone(),
        };
        let accounts = accounts::open(ports).unwrap();
        let approvals = crate::open_approvals(&store, &vault_of_host, &hub, &logger, &secrets, redactor).unwrap();
        // Nothing here calls it: the host holds one, over directories of the test.
        let workspaces = workspace::Setup {
            fugue_home: None,
            user_home: dir.join("home"),
            data_dir: dir.join("data"),
            runtime_dir: dir.join("run"),
            private_dirs: Vec::new(),
            clock: Arc::clone(&clock),
            ids: Arc::new(Sequence::new("workspace")),
            wait: workspace::WAIT,
            probe: Arc::new(|_| {}),
            policy_changed: interaction::policy_hook(&approvals),
        };
        let workspaces = WorkspaceHost::open(workspaces, Arc::clone(&store), Arc::clone(&hub), Arc::clone(&state), |_, _| {}).unwrap();
        let vendors = vendor::open(vendor::Host {
            workspaces: &workspaces,
            crash_point: None,
            vault: &vault_of_host,
            transcripts: &transcripts,
            hub: &hub,
            logger: &logger,
            processes: accounts.processes().clone(),
            accounts: accounts.registry(),
            data_dir: dir.join("data"),
            snapshots: Arc::new(vendor::NoSnapshots),
            listing_dir: dir.join("data").join("vendor-listing"),
            env: env.clone(),
            approvals: &approvals,
            socket: &dir.join("data/host.sock"),
        })
        .await
        .unwrap();
        let memory = memory::open(&store, Arc::clone(&workspaces), &hub, &logger).await.unwrap();
        let ssh = ssh::Ports::host(&store, &vault_of_host, &hub, &logger, transcripts.mask(), &env);
        let ssh = ssh::open(ssh::Ports { clock: Arc::clone(&clock), ids: Arc::new(Sequence::new("ssh")), ..ssh }).unwrap();
        let database = crate::services::database::open(
            &store,
            &vault_of_host,
            &logger,
            transcripts.mask(),
            Arc::clone(&ssh),
            dir.join("home"),
            Arc::clone(&clock),
        );
        let app_state = appstate::AppState::open(Arc::clone(&store), Arc::clone(&hub), Arc::clone(&clock)).unwrap();
        let core = Arc::new(Core {
            state: Arc::clone(&state),
            logger: Arc::clone(&logger),
            hub,
            store,
            vault: vault_of_host,
            transcripts,
            secrets,
            accounts,
            workspaces,
            vendors,
            approvals,
            memory,
            database,
            ssh,
            ui: Default::default(),
            work_items: tokio_util::task::TaskTracker::new(),
        });
        let (router, work_items) = crate::services::router(&core, &app_state, &env).unwrap();
        // As the daemon does.
        crate::services::database::keep_retention(&core.database, &core.vault, &core.logger, core.state.stream_end_rx());
        let procedures = router.procedures().map(str::to_owned).collect();
        let socket = dir.join("data/host.sock");
        let config = UnixServerBuilder::new().socket_path(&socket).drain_timeout(Duration::from_millis(100)).build().unwrap();
        let bound = BoundUnixServer::bind(config).unwrap();
        let closed_hooks = Arc::new(AtomicU64::new(0));
        let closed_notify = Arc::new(tokio::sync::Notify::new());
        let (counted, woken) = (Arc::clone(&closed_hooks), Arc::clone(&closed_notify));
        let hooks = Arc::new(HostHooks::for_core(&core).on_closed(move |_| {
            counted.fetch_add(1, Ordering::Release);
            woken.notify_waiters();
        }));
        let server = tokio::spawn(async move { bound.serve(router, shutdown_seen, hooks).await.unwrap() });
        Self { dir, core, clock: fake_clock, closed_hooks, closed_notify, socket, procedures, shutdown, server: Some(server), work_items }
    }

    /// Waits until at least `want` connections have finished all `HostHooks::on_closed` listeners,
    /// including `database.connection_closed`.
    pub(super) async fn wait_closed_hooks(&self, want: u64, timeout: Duration) {
        tokio::time::timeout(timeout, async {
            loop {
                let notified = self.closed_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.closed_hooks.load(Ordering::Acquire) >= want {
                    return;
                }
                notified.await;
            }
        })
        .await
        .unwrap();
    }

    pub(super) fn path(&self, relative: &str) -> PathBuf {
        self.dir.join(relative)
    }

    pub(super) async fn connect(&self) -> Client {
        Client(UnixChannel::connect(&self.socket, MAX_ANSWER).await.unwrap())
    }

    pub(super) async fn client(&self, kind: hostpb::ClientKind) -> Client {
        let client = self.connect().await;
        let hello = hostpb::HelloRequest {
            client_name: "served-test".to_owned(),
            supported_api_versions: vec!["v1".to_owned()],
            client_kind: kind.into(),
            ..Default::default()
        };
        let answer = client.hello(hello).await.unwrap();
        assert_eq!((answer.api_version.as_str(), answer.host_version.as_str()), ("v1", crate::state::HOST_VERSION));
        client
    }

    pub(super) async fn app(&self) -> Client {
        self.client(hostpb::ClientKind::CLIENT_KIND_APP).await
    }

    pub(super) async fn unlock(&self, client: &Client) {
        let request = vaultpb::UnlockRequest { passphrase: PASSWORD.as_bytes().to_vec(), ..Default::default() };
        client.unlock(request).await.unwrap();
    }

    pub(super) fn log(&self) -> String {
        fs::read_to_string(self.core.logger.path()).unwrap()
    }

    /// Ends the server, as a stop signal does before the services are closed.
    pub(super) async fn drain(&mut self) {
        self.shutdown.trigger(true);
        self.server.take().unwrap().await.unwrap();
    }

    pub(super) async fn stop(mut self) {
        self.work_items.close(DEADLINE).await;
        if self.server.is_some() {
            self.drain().await;
            self.core.accounts.close(DEADLINE).await.unwrap();
        }
        self.core.secrets.close(DEADLINE).await.unwrap();
        self.core.transcripts.close(DEADLINE).await.unwrap();
        self.core.vault.shutdown(DEADLINE).await.unwrap();
        self.core.store.close(DEADLINE).await.unwrap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Waits for `done`, which what was asked for brings about shortly.
pub(super) async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let waited = tokio::time::timeout(DEADLINE, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert!(waited.await.is_ok(), "{what} did not happen");
}
