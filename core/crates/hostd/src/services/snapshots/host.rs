//! The service as the running host builds it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_snapshot::HostEnv;
use fugue_vault::{State, Vault};
use futures::FutureExt;

use super::{Setup, Snapshots, TURN_CAP};
use crate::config::Config;
use crate::log::HostLogger;
use crate::services::transcript::Transcripts;
use crate::services::workspace::{MarkSource, Still, WorkspaceHost};
use crate::state::HostState;

impl Snapshots {
    /// Has the workspaces answer a turn's baseline from here.
    pub(crate) fn serve_baselines(self: &Arc<Self>, workspaces: &WorkspaceHost) {
        let held = Arc::clone(self);
        workspaces.serve_baselines(Arc::new(move |session, path| held.baseline(session, path)));
    }

    /// Has the workspaces mark changed lines by the baselines, for the sessions `records` knows
    /// and while `vault` is unlocked.
    pub(crate) fn serve_marks(self: &Arc<Self>, workspaces: &WorkspaceHost, records: Arc<Transcripts>, vault: Vault) {
        let held = Arc::clone(self);
        workspaces.serve_marks(MarkSource {
            holders: Box::new(move |path| held.baseline_holders(path)),
            workspace_of: Box::new(move |session| {
                let records = Arc::clone(&records);
                async move { records.records().snapshot(&session).await.ok().map(|found| found.workspace_id) }.boxed()
            }),
            unlocked: Box::new(move || {
                let epoch = vault.snapshot();
                let vault = vault.clone();
                (epoch.state == State::Unlocked).then(|| Box::new(move || vault.snapshot() == epoch) as Still)
            }),
        });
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
