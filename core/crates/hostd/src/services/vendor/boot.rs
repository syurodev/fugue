//! The runtime as the host builds it: the Claude adapter over the host's environment, the
//! workspaces for the working directory, and the seams of FUG-622 and FUG-623 closed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_claude::{ClaudeAdapter, ClaudeConfig};
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_process::{Event, ProcessHost};
use fugue_storage::Store;
use fugue_transcript::Redactor;
use fugue_vault::Vault;
use fugue_workspace::{Paths, Workspaces};

use super::{NoSnapshots, Ports, RefuseAll, VendorSessions};
use crate::config::LogLevel;
use crate::events::EventHub;
use crate::log::HostLogger;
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
}

fn workspaces(data_dir: &Path, clock: Arc<dyn Clock>, ids: Arc<dyn IdGenerator>) -> Result<Workspaces, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|home| home.is_absolute());
    let home = home.ok_or("cannot determine the home directory; set HOME")?;
    let fugue_home = std::env::var(ENV_FUGUE_HOME).ok();
    // As the Go host: XDG_RUNTIME_DIR, else a per user directory under the temporary one.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute());
    let runtime = runtime.unwrap_or_else(|| std::env::temp_dir().join("fugue"));
    let paths = Paths::resolve(fugue_home.as_deref(), &home, data_dir, &runtime).map_err(|e| format!("resolve the directories: {e}"))?;
    // No grant exists to end yet (FUG-623).
    Ok(Workspaces::new(paths, &home, clock, ids, Arc::new(|_: &str| {})))
}

fn adapter(transcripts: &Transcripts, logger: &Arc<HostLogger>, ids: Arc<dyn IdGenerator>) -> ClaudeAdapter {
    let reports = Arc::clone(logger);
    let processes = ProcessHost::new(std::env::var_os("PATH").unwrap_or_default(), move |event| {
        if let Event::Exited { session_id, pid, exit_code, .. } = event {
            let code = exit_code.unwrap_or(-1);
            reports.log(LogLevel::Info, &format!("vendor process exited session_id={session_id} pid={pid} exit_code={code}"));
        }
    });
    let redactor: Arc<dyn Redactor> = transcripts.mask();
    let mut config = ClaudeConfig::new(processes, redactor, ids);
    config.host_env = std::env::vars_os().collect();
    config.xdg_runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    ClaudeAdapter::new(config)
}

/// Recovers what the previous host left and returns the runtime.
pub(crate) async fn open(host: Host<'_>) -> Result<Arc<VendorSessions>, String> {
    let Host { data_dir, crash_point, store, vault, transcripts, hub, logger } = host;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids: Arc<dyn IdGenerator> = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let ports = Ports {
        store: Arc::clone(store),
        vault: vault.clone(),
        transcripts: Arc::clone(transcripts),
        hub: Arc::clone(hub),
        logger: Arc::clone(logger),
        adapter: Arc::new(adapter(transcripts, logger, Arc::clone(&ids))),
        workspaces: Arc::new(workspaces(data_dir, clock, Arc::clone(&ids))?),
        ids,
        snapshots: Arc::new(NoSnapshots),
        relay: Arc::new(RefuseAll),
        crash_point,
    };
    VendorSessions::open(ports).await.map_err(|e| format!("open the vendor sessions: {e}"))
}
