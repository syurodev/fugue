//! The readiness probe of the host start (FUG-398), the Rust side of `probeHost` in `desktop/src/hostlink/socket.ts`:
//! discovery, the same trust checks as a connection, and a dial. It sends nothing. `Prober` owns a tiny
//! runtime so a caller without one (the host supervisor's thread) can poll.

use std::io;
use std::path::Path;

use super::discovery;
use super::error::LinkError;
use super::trust::dial_trusted;

pub use super::discovery::{data_dir, ENV_DATA_DIR};

pub struct Prober {
    runtime: tokio::runtime::Runtime,
}

impl Prober {
    pub fn new() -> io::Result<Self> {
        Ok(Self { runtime: tokio::runtime::Builder::new_current_thread().enable_all().build()? })
    }

    /// `Ok` when a trusted host answers on its socket in `data_dir`; `NotRunning` when none does;
    /// `Untrusted` when a trust check failed (nothing was sent).
    pub fn probe(&self, data_dir: &Path) -> Result<(), LinkError> {
        self.runtime.block_on(async {
            let socket = discovery::socket_path(data_dir)?;
            dial_trusted(&socket).await.map(drop)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_data_dir_has_no_host() {
        let dir = tempfile::tempdir().unwrap();
        let prober = Prober::new().unwrap();
        assert!(matches!(prober.probe(dir.path()), Err(LinkError::Untrusted(_) | LinkError::NotRunning)));
    }
}
