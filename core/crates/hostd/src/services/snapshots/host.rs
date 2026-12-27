//! The service as the running host builds it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_snapshot::HostEnv;

use super::{Setup, Snapshots, TURN_CAP};
use crate::config::Config;
use crate::log::HostLogger;
use crate::services::workspace::WorkspaceHost;
use crate::state::HostState;

impl Snapshots {
    /// Has the workspaces answer a turn's baseline from here.
    pub(crate) fn serve_baselines(self: &Arc<Self>, workspaces: &WorkspaceHost) {
        let held = Arc::clone(self);
        workspaces.serve_baselines(Arc::new(move |session, path| held.baseline(session, path)));
    }
}

/// The directories of the host that no turn records, beside the data directory.
fn private_dirs(cfg: &Config, socket_path: &Path, runtime_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = cfg.private_dirs(socket_path, runtime_dir);
    dirs.push(runtime_dir.join("fugue"));
    dirs
}

/// What the running host builds its turn snapshots from.
pub(super) fn setup(
    cfg: &Config,
    data_dir: &Path,
    socket_path: &Path,
    logger: &Arc<HostLogger>,
    state: &Arc<HostState>,
) -> Result<Setup, String> {
    let runtime_dir = cfg.runtime_dir_or_temp()?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    Ok(Setup {
        data_dir: data_dir.to_owned(),
        private_dirs: private_dirs(cfg, socket_path, &runtime_dir),
        env: HostEnv::from_process(),
        vars: std::env::vars_os().collect(),
        turn_cap: TURN_CAP,
        clock,
        ids,
        logger: Arc::clone(logger),
        state: Arc::clone(state),
    })
}

/// The turn snapshots, which keep the host's own directories out of every turn.
pub(crate) async fn for_host(
    cfg: &Config,
    data_dir: &Path,
    socket_path: &Path,
    logger: &Arc<HostLogger>,
    state: &Arc<HostState>,
) -> Result<Arc<Snapshots>, String> {
    let setup = setup(cfg, data_dir, socket_path, logger, state)?;
    Snapshots::open(setup).await.map_err(|e| format!("open the turn snapshots: {e}"))
}
