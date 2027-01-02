//! Purpose: `fugue.database.v1.DatabaseService`: the connections, the reading of connection URLs,
//! the provided passwords and the query history (the port of that part of `database_handler.go`
//! and `database_service.go`). Every other method of the service answers `unimplemented`. Only the
//! app client may call. It also keeps the history's retention.
//! Owner: database module (FUG-672).
//! Callers: `services::router` and `main`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use fugue_database::{Answer, Database, Host, Parts, HISTORY_PRUNE_EVERY};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::{CallContext, ConnectionId, RpcError, RpcMessage, RpcResult, RpcRouter};
use fugue_secretstore::SecretStore;
use fugue_storage::Store;
use fugue_vault::{State, Vault};
use tokio::sync::watch;

use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::log::HostLogger;
use crate::services::transcript::Masker;
use crate::services::Core;
use crate::state::{ClientKind, HostState};

pub(crate) mod agent;
mod calls;
mod catalog_calls;
mod query_calls;
mod query_wire;
mod ui;
#[cfg(test)]
#[path = "tests/ui.rs"]
mod ui_tests;
mod wire;

pub(crate) use ui::ui_module;

const SERVICE: &str = "fugue.database.v1.DatabaseService";
/// The Go host's limit for the service: a statement of 1 MiB and its framing.
const REQUEST_MAX_BYTES: usize = (1 << 20) + 64 * 1024;

/// What the host does for the database module.
struct Side {
    mask: Arc<dyn Masker>,
    logger: Arc<HostLogger>,
}

impl Host for Side {
    fn secrets_changed(&self) -> Answer<'_, ()> {
        Box::pin(async {
            // The change is committed, so it is answered; the mask withholds all until it reads.
            if let Err(error) = self.mask.reread().await {
                self.logger.log(LogLevel::Warn, &format!("read the protected values: {}", error.code()));
            }
        })
    }

    fn secrets_held(&self, values: Vec<Secret<Vec<u8>>>) -> Answer<'_, ()> {
        let mask = Arc::clone(&self.mask);
        Box::pin(async move {
            // Building the detector takes a while: not on the runtime's thread.
            let added = tokio::task::spawn_blocking(move || values.into_iter().for_each(|value| mask.mask_once(value))).await;
            if added.is_err() {
                self.logger.log(LogLevel::Warn, "mask a database secret held in memory");
            }
        })
    }

    fn warn(&self, what: &'static str, code: Code) {
        self.logger.log(LogLevel::Warn, &format!("{what}: {code}"));
    }
}

/// The module over the host's store, vault and SSH configurations.
pub(crate) fn open(
    store: &Arc<Store>,
    vault: &Vault,
    logger: &Arc<HostLogger>,
    mask: Arc<dyn Masker>,
    ssh: Arc<crate::services::ssh::SshConfigs>,
    home: PathBuf,
) -> Arc<Database> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let random: Arc<dyn fugue_platform::ids::Random> = Arc::new(OsRandom);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::clone(&random)));
    let secrets = SecretStore::new(Arc::clone(store), vault.clone(), Arc::clone(&clock), ids.clone());
    let host = Arc::new(Side { mask: Arc::clone(&mask), logger: Arc::clone(logger) });
    let database = Database::new(Parts {
        store: Arc::clone(store),
        vault: vault.clone(),
        secrets,
        clock,
        ids,
        random,
        ssh: Some(ssh.for_database()),
        host,
        home,
    });
    // Weak: the database holds the mask.
    let held = Arc::downgrade(&database);
    mask.keep_masked(Box::new(move |limit| held.upgrade().map(|database| database.held_secrets(limit)).unwrap_or_default()));
    database
}

/// Applies the history's retention now, once a day and at each unlock, until the host drains; with
/// the vault open it then removes the secrets no connection names.
pub(crate) fn keep_retention(db: &Arc<Database>, vault: &Vault, logger: &Arc<HostLogger>, mut draining: watch::Receiver<bool>) {
    let (db, logger) = (Arc::clone(db), Arc::clone(logger));
    let mut changes = vault.observe();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(HISTORY_PRUNE_EVERY);
        loop {
            let due = tokio::select! {
                _ = draining.wait_for(|draining| *draining) => return,
                _ = every.tick() => true,
                alive = changes.changed() => {
                    if !alive {
                        return;
                    }
                    changes.latest().state == State::Unlocked
                }
            };
            if !due {
                continue;
            }
            if let Err(error) = db.prune_history().await {
                logger.log(LogLevel::Warn, &format!("prune database history: {}", error.code()));
            }
            if changes.latest().state != State::Unlocked {
                continue;
            }
            if let Err(error) = db.sweep_secrets().await {
                logger.log(LogLevel::Warn, &format!("sweep database secrets: {}", error.code()));
            }
        }
    });
}

/// A leased connection of the app; every other client is refused.
fn admit(state: &HostState, ctx: &CallContext) -> RpcResult<ConnectionId> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    match state.require_leased(conn)? {
        ClientKind::App => Ok(conn),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may manage database connections"))),
    }
}

/// What a client is told when the module refuses: the sentence names the call, as the Go host's
/// does, and the code is the module's.
fn refused(action: &'static str) -> impl Fn(Error) -> RpcError {
    move |error| rpc_error(&Error::wrap(error.code(), action, error))
}

struct Routes<'a> {
    router: RpcRouter,
    core: &'a Arc<Core>,
}

impl Routes<'_> {
    /// `take` runs before the caller is looked at: it puts the secrets of a request where they are
    /// wiped, whatever refuses the call.
    fn add<Req, Args, Res, Fut>(mut self, method: &str, take: fn(Req) -> Args, handler: fn(Arc<Database>, Args) -> Fut) -> RpcResult<Self>
    where
        Req: RpcMessage,
        Args: Send + 'static,
        Res: RpcMessage,
        Fut: Future<Output = RpcResult<Res>> + Send + 'static,
    {
        let (state, db) = (Arc::clone(&self.core.state), Arc::clone(&self.core.database));
        self.router = self
            .router
            .route_unary(SERVICE, method, move |ctx, req: Req| {
                let (state, db, args) = (Arc::clone(&state), Arc::clone(&db), take(req));
                async move {
                    admit(&state, &ctx)?;
                    handler(db, args).await
                }
            })
            .with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)?;
        Ok(self)
    }

    fn add_with_conn<Req, Res, Fut>(mut self, method: &str, handler: fn(Arc<Database>, ConnectionId, Req) -> Fut) -> RpcResult<Self>
    where
        Req: RpcMessage,
        Res: RpcMessage,
        Fut: Future<Output = RpcResult<Res>> + Send + 'static,
    {
        let (state, db) = (Arc::clone(&self.core.state), Arc::clone(&self.core.database));
        self.router = self
            .router
            .route_unary(SERVICE, method, move |ctx, req: Req| {
                let (state, db) = (Arc::clone(&state), Arc::clone(&db));
                async move {
                    let conn = admit(&state, &ctx)?;
                    handler(db, conn, req).await
                }
            })
            .with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)?;
        Ok(self)
    }
}

/// Adds the service to the router.
pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcResult<RpcRouter> {
    use calls as c;
    use catalog_calls as cat;
    use query_calls as q;
    let routes = Routes { router, core }
        .add("ListConnections", std::convert::identity::<pb::ListConnectionsRequest>, c::list)?
        .add("GetConnection", std::convert::identity::<pb::GetConnectionRequest>, c::get)?
        .add("SaveConnection", c::take_save, c::save)?
        .add("DeleteConnection", std::convert::identity::<pb::DeleteConnectionRequest>, c::delete)?
        .add("DuplicateConnection", std::convert::identity::<pb::DuplicateConnectionRequest>, c::duplicate)?
        .add("ParseConnectionURL", c::take_url, c::parse_url)?
        .add("ProvidePassword", c::take_provided, c::provide_password)?
        .add("ListDatabases", std::convert::identity::<pb::ListDatabasesRequest>, c::list_databases)?
        .add("ListSchemas", std::convert::identity::<pb::ListSchemasRequest>, cat::list_schemas)?
        .add("ListObjects", std::convert::identity::<pb::ListObjectsRequest>, cat::list_objects)?
        .add("DescribeTable", std::convert::identity::<pb::DescribeTableRequest>, cat::describe_table)?
        .add("RefreshSchema", std::convert::identity::<pb::RefreshSchemaRequest>, cat::refresh_schema)?
        .add("TableDdl", std::convert::identity::<pb::TableDdlRequest>, cat::table_ddl)?
        .add("CompletionSnapshot", std::convert::identity::<pb::CompletionSnapshotRequest>, cat::completion_snapshot)?
        .add("ListHistory", std::convert::identity::<pb::ListHistoryRequest>, c::list_history)?
        .add("ClearHistory", std::convert::identity::<pb::ClearHistoryRequest>, c::clear_history)?
        .add("OpenSession", std::convert::identity::<pb::OpenSessionRequest>, q::open_session)?
        .add("CloseSession", std::convert::identity::<pb::CloseSessionRequest>, q::close_session)?
        .add("RunQuery", std::convert::identity::<pb::RunQueryRequest>, q::run_query)?
        .add("FetchPage", std::convert::identity::<pb::FetchPageRequest>, q::fetch_page)?
        .add("FetchCell", std::convert::identity::<pb::FetchCellRequest>, q::fetch_cell)?
        .add("CancelQuery", std::convert::identity::<pb::CancelQueryRequest>, q::cancel_query)?
        .add("TransactionState", std::convert::identity::<pb::TransactionStateRequest>, q::transaction_state)?
        .add("Commit", std::convert::identity::<pb::CommitRequest>, q::commit)?
        .add("Rollback", std::convert::identity::<pb::RollbackRequest>, q::rollback)?
        .add("BrowseTable", std::convert::identity::<pb::BrowseTableRequest>, q::browse_table)?
        .add("CountRows", std::convert::identity::<pb::CountRowsRequest>, q::count_rows)?
        .add_with_conn("RegisterExportGrant", q::register_export_grant)?
        .add_with_conn("ExportResult", q::export_result)?;
    let (state, db) = (Arc::clone(&core.state), Arc::clone(&core.database));
    let router =
        routes.router.route_server_stream(SERVICE, "TestConnection", REQUEST_MAX_BYTES, move |ctx, req: pb::TestConnectionRequest| {
            let (state, db, args) = (Arc::clone(&state), Arc::clone(&db), c::take_test(req));
            async move {
                admit(&state, &ctx)?;
                c::test_connection(db, args).await
            }
        });
    Ok(router)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::DirBuilderExt;
    use std::path::PathBuf;
    use std::sync::Weak;

    use fugue_platform::ids::Sequence;
    use fugue_vault::KeyringStore;

    use super::*;
    use crate::services::transcript::Protected;

    struct NoKeyring;

    impl KeyringStore for NoKeyring {
        fn load(&self) -> Result<Option<Vec<u8>>, Error> {
            Ok(None)
        }

        fn create(&self, _: &[u8], _: &Weak<()>) -> Result<(), Error> {
            Err(Error::new(Code::Internal, "the test has no keyring"))
        }
    }

    #[tokio::test]
    async fn what_the_database_holds_in_memory_only_is_masked() {
        let dir = std::env::temp_dir().join(format!("fugue-database-mask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        let vault = Vault::new(NoKeyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
        let secrets = SecretStore::new(store, vault, Arc::new(SystemClock), Arc::new(Sequence::new("secret")));
        let mask = Arc::new(Protected::new(secrets));
        let logger = Arc::new(HostLogger::open(&dir, fugue_rpc::current_euid().unwrap(), LogLevel::Error).unwrap());
        let side = Side { mask: mask.clone(), logger };
        side.secrets_held(vec![Secret::new(b"zq7-held-value-4471".to_vec())]).await;
        let shown = fugue_transcript::Redactor::redact(mask.as_ref(), "it is zq7-held-value-4471 here").into_owned();
        assert!(!shown.contains("zq7-held-value-4471"), "{shown}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The minimum-cost keyring of the Go host's tests.
    const KEYRING: &str = include_str!("../../../../../../internal/vault/testdata/keyring-cheap.json");

    struct CheapKeyring;

    impl KeyringStore for CheapKeyring {
        fn load(&self) -> Result<Option<Vec<u8>>, Error> {
            Ok(Some(KEYRING.as_bytes().to_vec()))
        }

        fn create(&self, _: &[u8], _: &Weak<()>) -> Result<(), Error> {
            Err(Error::new(Code::Internal, "the test keyring is read only"))
        }
    }

    /// A mask over an unlocked vault in a directory of its own.
    async fn unlocked(name: &str) -> (PathBuf, Arc<Store>, Vault, Arc<Protected>) {
        let dir = std::env::temp_dir().join(format!("fugue-database-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
        let vault = Vault::new(CheapKeyring, &Sequence::new("vault"), Arc::new(OsRandom), Arc::new(SystemClock)).unwrap();
        vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();
        let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("secret")));
        let mask = Arc::new(Protected::new(secrets));
        mask.ready().await.unwrap();
        (dir, store, vault, mask)
    }

    #[tokio::test]
    async fn what_was_copied_before_a_lock_does_not_go_back_in_the_mask() {
        let (dir, _store, vault, mask) = unlocked("copied").await;
        let (locking, asked) = (vault, Arc::downgrade(&mask));
        mask.keep_masked(Box::new(move |limit| {
            assert_eq!(limit, 192);
            // A call runs alone from before its look at the vault.
            assert!(asked.upgrade().unwrap().is_giving());
            locking.lock();
            vec![Secret::new(b"zq7-held-value-4471".to_vec())]
        }));
        // The lock lands while the values are copied; at the second call it has been there.
        for typed in ["typed-answer-0001", "typed-answer-0002"] {
            mask.mask_once(Secret::new(typed.as_bytes().to_vec()));
            let shown = fugue_transcript::Redactor::redact(mask.as_ref(), "it is zq7-held-value-4471 here").into_owned();
            assert!(shown.contains("zq7-held-value-4471"), "{typed}: {shown}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_held_password_is_not_pushed_out_of_the_mask() {
        let (dir, store, vault, mask) = unlocked("held").await;
        let mask: Arc<dyn Masker> = mask;
        let logger = Arc::new(HostLogger::open(&dir, fugue_rpc::current_euid().unwrap(), LogLevel::Error).unwrap());
        let hub = crate::events::EventHub::new("test-incarnation".to_owned());
        let ssh =
            crate::services::ssh::open(crate::services::ssh::Ports::host(&store, &vault, &hub, &logger, Arc::clone(&mask), &[])).unwrap();
        let database = open(&store, &vault, &logger, Arc::clone(&mask), ssh, dir.clone());
        database.parse_url("postgres://app:zq7-held-value-4471@db.example/shop").await.unwrap();
        // As many other values as there are places.
        for i in 0..256 {
            mask.mask_once(Secret::new(format!("typed-answer-{i:04}").into_bytes()));
        }
        let text = "it is zq7-held-value-4471 here typed-answer-0255";
        let shown = fugue_transcript::Redactor::redact(mask.as_ref(), text).into_owned();
        assert!(!shown.contains("zq7-held-value-4471") && !shown.contains("typed-answer-0255"), "{shown}");
        assert!(shown.starts_with("it is "), "{shown}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
