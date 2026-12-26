//! The runtime as the host builds it: the Claude adapter over the host's environment, the
//! workspaces for the working directory, and the approvals.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_claude::{ClaudeAdapter, ClaudeConfig};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_process::ProcessHost;
use fugue_storage::Store;
use fugue_transcript::Redactor;
use fugue_vault::Vault;
use fugue_vendor_contract::Accounts;
use fugue_workspace::{Paths, Workspaces};

use super::{Ports, TurnSnapshots, VendorSessions};
use crate::events::EventHub;
use crate::log::HostLogger;
use crate::services::interaction::Approvals;
use crate::services::transcript::Transcripts;

/// How long the sessions may take to stop and be recorded when the host ends.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(15);
/// How long a vendor may take to end by itself when the host stops; then it is killed. Well
/// inside [`STOP_LIMIT`], which the recording of the close needs too.
pub(super) const KILL_AFTER: Duration = Duration::from_secs(5);

const ENV_FUGUE_HOME: &str = "SYNX_FUGUE_HOME";

/// What the host already has.
pub(crate) struct Host<'a> {
    pub(crate) data_dir: &'a Path,
    pub(crate) crash_point: Option<String>,
    pub(crate) store: &'a Arc<Store>,
    pub(crate) vault: &'a Vault,
    pub(crate) transcripts: &'a Arc<Transcripts>,
    pub(crate) hub: &'a Arc<EventHub>,
    pub(crate) logger: &'a Arc<HostLogger>,
    /// Where the host's processes run, which a forced exit kills.
    pub(crate) processes: ProcessHost,
    pub(crate) accounts: &'a Arc<Accounts>,
    /// The turn snapshots, `services::snapshots` in the running host.
    pub(crate) snapshots: Arc<dyn TurnSnapshots>,
    /// Where what a vendor asks goes.
    pub(crate) approvals: &'a Arc<Approvals>,
    /// The environment of the host: the vendor's, and where the user's directories are.
    pub(crate) env: Vec<(OsString, OsString)>,
}

fn var<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsString> {
    env.iter().find(|(key, _)| key == name).map(|(_, value)| value)
}

pub(super) fn workspaces(
    data_dir: &Path,
    env: &[(OsString, OsString)],
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
) -> Result<Workspaces, String> {
    let home = var(env, "HOME").map(PathBuf::from).filter(|home| home.is_absolute());
    let home = home.ok_or("cannot determine the home directory; set HOME")?;
    let fugue_home = var(env, ENV_FUGUE_HOME).and_then(|home| home.to_str());
    // As the Go host: XDG_RUNTIME_DIR, else a per user directory under the temporary one.
    let runtime = var(env, "XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute());
    let runtime = runtime.unwrap_or_else(|| std::env::temp_dir().join("fugue"));
    let paths = Paths::resolve(fugue_home, &home, data_dir, &runtime).map_err(|e| format!("resolve the directories: {e}"))?;
    // The workspace service changes these workspaces while sessions start, so this model only reads
    // them; its hook, not this one, ends the grants of a changed workspace.
    Ok(Workspaces::new(paths, &home, clock, ids, Arc::new(|_: &str| {})).without_recording())
}

fn adapter(processes: ProcessHost, env: Vec<(OsString, OsString)>, transcripts: &Transcripts, ids: Arc<dyn IdGenerator>) -> ClaudeAdapter {
    let redactor: Arc<dyn Redactor> = transcripts.mask();
    let mut config = ClaudeConfig::new(processes, redactor, ids);
    config.xdg_runtime_dir = var(&env, "XDG_RUNTIME_DIR").and_then(|dir| dir.to_str()).unwrap_or_default().to_owned();
    config.host_env = env;
    ClaudeAdapter::new(config)
}

/// Recovers what the previous host left and returns the runtime.
pub(crate) async fn open(host: Host<'_>) -> Result<Arc<VendorSessions>, String> {
    let Host { data_dir, crash_point, store, vault, transcripts, hub, logger, processes, accounts, snapshots, approvals, env } = host;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let workspaces = workspaces(data_dir, &env, clock, Arc::clone(&ids))?;
    let ports = Ports {
        store: Arc::clone(store),
        vault: vault.clone(),
        transcripts: Arc::clone(transcripts),
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
        workspaces: Arc::new(workspaces),
        adapter: Arc::new(adapter(processes.clone(), env, transcripts, Arc::clone(&ids))),
        processes,
        ids,
        snapshots,
        relay: approvals.relay(),
        accounts: Arc::clone(accounts),
        crash_point,
    };
    VendorSessions::open(ports).await.map_err(|e| format!("open the vendor sessions: {e}"))
}
