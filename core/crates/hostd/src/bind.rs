//! The socket of the host.

use std::path::Path;
use std::time::Duration;

use fugue_rpc::{BoundUnixServer, UnixServerBuilder};
use rustix::process::{test_kill_process, Pid};
use tokio::net::UnixStream;

const TRIES: u32 = 20;
const BETWEEN: Duration = Duration::from_millis(50);

/// Binds the host socket. A Go host started at the same moment takes the socket before it asks
/// for the data directory lock this host holds, finds it held and gives the socket up: so a
/// taken socket is tried again for about a second, and both do not fail.
///
/// Giving it up, the Go host closes the socket, which removes the path, and then removes the path
/// once more, whatever is there by then. Only its process being gone says that it is past that, so
/// a socket won from another process is looked at again after that process left.
pub(crate) async fn bind_socket(path: &Path) -> Result<BoundUnixServer, String> {
    bind_beside(path, running).await
}

/// [`bind_socket`], with what says whether a process still runs.
async fn bind_beside(path: &Path, runs: impl Fn(i32) -> bool) -> Result<BoundUnixServer, String> {
    let mut holder = None;
    for tried in 0..=TRIES {
        let config = UnixServerBuilder::new().socket_path(path).build().map_err(|e| format!("socket config: {e}"))?;
        match BoundUnixServer::bind(config) {
            Ok(bound) => {
                if tried == 0 {
                    return Ok(bound);
                }
                gone(holder, &runs).await;
                if path.exists() {
                    return Ok(bound);
                }
            }
            Err(err) if tried == TRIES => return Err(format!("bind socket: {err}")),
            Err(_) => {
                holder = listener(path).await.or(holder);
                tokio::time::sleep(BETWEEN).await;
            }
        }
    }
    Err("bind socket: the socket keeps being removed".to_owned())
}

/// The process that listens at `path`, as the kernel tells it.
async fn listener(path: &Path) -> Option<i32> {
    UnixStream::connect(path).await.ok()?.peer_cred().ok()?.pid().filter(|pid| *pid > 0)
}

/// Waits for `holder` to be gone, for about a second at most. At least one pause, for a holder
/// that could not be told.
async fn gone(holder: Option<i32>, runs: &impl Fn(i32) -> bool) {
    tokio::time::sleep(BETWEEN).await;
    let Some(holder) = holder else { return };
    for _ in 0..TRIES {
        if !runs(holder) {
            return;
        }
        tokio::time::sleep(BETWEEN).await;
    }
}

fn running(pid: i32) -> bool {
    Pid::from_raw(pid).is_some_and(|pid| test_kill_process(pid).is_ok())
}

#[cfg(test)]
#[path = "tests/bind.rs"]
mod tests;
