//! The socket of the host.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use fugue_rpc::{BoundUnixServer, UnixServerBuilder};
use rustix::process::{test_kill_process, Pid};
use tokio::net::UnixStream;

const TRIES: u32 = 20;
const BETWEEN: Duration = Duration::from_millis(50);
const REMOVED: &str = "bind socket: the socket keeps being removed";

/// The socket this host bound, and which file it made at the path.
pub(crate) struct Socket {
    server: BoundUnixServer,
    file: Option<(u64, u64)>,
}

impl Socket {
    fn new(server: BoundUnixServer) -> Self {
        let file = file_at(server.socket_path());
        Self { server, file }
    }

    /// Whether the path still leads here.
    fn is_at_its_path(&self) -> bool {
        self.file.is_some() && file_at(self.server.socket_path()) == self.file
    }

    /// The server to serve on, asked for right before the host announces itself. A Go host that
    /// gave the socket up removes the path once more, and that can fall just after the first try
    /// here bound it: a socket that is no longer at its path is bound anew.
    pub(crate) async fn reachable(self) -> Result<BoundUnixServer, String> {
        let mut socket = self;
        for _ in 0..TRIES {
            if socket.is_at_its_path() {
                return Ok(socket.server);
            }
            let path = socket.server.socket_path().to_owned();
            drop(socket);
            socket = bind_socket(&path).await?;
        }
        Err(REMOVED.to_owned())
    }
}

/// Which file is at `path`. A listener keeps its own, so no other file gets the same numbers.
fn file_at(path: &Path) -> Option<(u64, u64)> {
    fs::symlink_metadata(path).ok().map(|found| (found.dev(), found.ino()))
}

/// Binds the host socket. A Go host started at the same moment takes the socket before it asks
/// for the data directory lock this host holds, finds it held and gives the socket up: so a
/// taken socket is tried again for about a second, and both do not fail.
///
/// Giving it up, the Go host closes the socket, which removes the path, and then removes the path
/// once more, whatever is there by then. Only its process being gone says that it is past that, so
/// a socket won from another process is looked at again after that process left.
pub(crate) async fn bind_socket(path: &Path) -> Result<Socket, String> {
    bind_beside(path, running).await
}

/// [`bind_socket`], with what says whether a process still runs.
async fn bind_beside(path: &Path, runs: impl Fn(i32) -> bool) -> Result<Socket, String> {
    let mut holder = None;
    for tried in 0..=TRIES {
        let config = UnixServerBuilder::new().socket_path(path).build().map_err(|e| format!("socket config: {e}"))?;
        match BoundUnixServer::bind(config) {
            Ok(bound) => {
                let socket = Socket::new(bound);
                if tried == 0 {
                    return Ok(socket);
                }
                gone(holder, &runs).await;
                if socket.is_at_its_path() {
                    return Ok(socket);
                }
            }
            Err(err) if tried == TRIES => return Err(format!("bind socket: {err}")),
            Err(_) => {
                holder = listener(path).await.or(holder);
                tokio::time::sleep(BETWEEN).await;
            }
        }
    }
    Err(REMOVED.to_owned())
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
