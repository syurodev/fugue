//! The runtime as the host builds it: the Claude adapter over the host's environment, the
//! workspace service for the working directory, and the approvals.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_claude::{ClaudeAdapter, ClaudeConfig};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_process::ProcessHost;
use fugue_transcript::Redactor;
use fugue_vault::Vault;
use fugue_vendor_contract::Accounts;

use super::{Homes, Logins, Ports, SessionWorkspaces, TurnSnapshots, VendorSessions};
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;
use crate::services::interaction::Approvals;
use crate::services::sessiontools::Bridge;
use crate::services::transcript::Transcripts;
use crate::services::workspace::WorkspaceHost;

/// How long the sessions may take to stop and be recorded when the host ends.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(15);
/// How long a vendor may take to end by itself when the host stops; then it is killed. Well
/// inside [`STOP_LIMIT`], which the recording of the close needs too.
pub(super) const KILL_AFTER: Duration = Duration::from_secs(5);

/// What the host already has.
pub(crate) struct Host<'a> {
    pub(crate) workspaces: &'a Arc<WorkspaceHost>,
    pub(crate) crash_point: Option<String>,
    pub(crate) vault: &'a Vault,
    pub(crate) transcripts: &'a Arc<Transcripts>,
    pub(crate) hub: &'a Arc<EventHub>,
    pub(crate) logger: &'a Arc<HostLogger>,
    /// The data directory, which holds the homes of the extra accounts.
    pub(crate) data_dir: PathBuf,
    /// The logins of the machine's own accounts.
    pub(crate) logins: Arc<dyn Logins>,
    /// Where the host's processes run, which a forced exit kills.
    pub(crate) processes: ProcessHost,
    pub(crate) accounts: &'a Arc<Accounts>,
    /// The turn snapshots, `services::snapshots` in the running host.
    pub(crate) snapshots: Arc<dyn TurnSnapshots>,
    /// Where a model listing runs: a directory with no project in it.
    pub(crate) listing_dir: PathBuf,
    /// Where what a vendor asks goes.
    pub(crate) approvals: &'a Arc<Approvals>,
    /// The host's socket, which the MCP bridge of a session dials.
    pub(crate) socket: &'a Path,
    /// The environment of the host: the vendor's, and where the user's directories are.
    pub(crate) env: Vec<(OsString, OsString)>,
}

fn var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsString> {
    env.iter().find(|(key, _)| key == name).map(|(_, value)| value)
}

fn adapter(
    processes: ProcessHost,
    env: Vec<(OsString, OsString)>,
    transcripts: &Transcripts,
    ids: Arc<dyn IdGenerator>,
    listing_dir: PathBuf,
) -> ClaudeAdapter {
    let redactor: Arc<dyn Redactor> = transcripts.mask();
    let mut config = ClaudeConfig::new(processes, redactor, ids);
    config.xdg_runtime_dir = var(&env, "XDG_RUNTIME_DIR").and_then(|dir| dir.to_str()).unwrap_or_default().to_owned();
    config.host_env = env;
    config.listing_dir = listing_dir;
    ClaudeAdapter::new(config)
}

/// Recovers what the previous host left and returns the runtime.
pub(crate) async fn open(host: Host<'_>) -> Result<Arc<VendorSessions>, String> {
    let Host {
        workspaces,
        crash_point,
        vault,
        transcripts,
        hub,
        logger,
        processes,
        accounts,
        snapshots,
        approvals,
        listing_dir,
        socket,
        env,
        data_dir,
        logins,
    } = host;
    let bridge = Bridge::of_this_host(socket);
    if bridge.is_none() {
        logger.log(LogLevel::Warn, "fugue-mcp-bridge is not beside this host: vendor sessions start without Fugue tools");
    }
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let user_home = var(&env, "HOME").map(PathBuf::from).filter(|home| home.is_absolute());
    let homes = Homes::new(Arc::clone(workspaces) as _, logins, data_dir, user_home);
    let ports = Ports {
        vault: vault.clone(),
        transcripts: Arc::clone(transcripts),
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
        workspaces: Arc::clone(workspaces) as Arc<dyn SessionWorkspaces>,
        adapter: Arc::new(adapter(processes.clone(), env, transcripts, Arc::clone(&ids), listing_dir)),
        processes,
        ids,
        snapshots,
        relay: approvals.relay(),
        accounts: Arc::clone(accounts),
        homes,
        bridge,
        crash_point,
    };
    VendorSessions::open(ports).await.map_err(|e| format!("open the vendor sessions: {e}"))
}
