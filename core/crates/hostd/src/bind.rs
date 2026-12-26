//! The socket of the host.

use std::path::Path;
use std::time::Duration;

use fugue_rpc::{BoundUnixServer, UnixServerBuilder};

const TRIES: u32 = 20;
const BETWEEN: Duration = Duration::from_millis(50);

/// Binds the host socket. A Go host started at the same moment takes the socket before it asks
/// for the data directory lock this host holds, finds it held and gives the socket up: so a
/// taken socket is tried again for about a second, and both do not fail.
pub(crate) async fn bind_socket(path: &Path) -> Result<BoundUnixServer, String> {
    for tried in 0..=TRIES {
        let config = UnixServerBuilder::new().socket_path(path).build().map_err(|e| format!("socket config: {e}"))?;
        match BoundUnixServer::bind(config) {
            Ok(bound) => {
                if tried == 0 {
                    return Ok(bound);
                }
                // The Go host removes its path once more after it closed the socket: look again
                // once that is over.
                tokio::time::sleep(BETWEEN).await;
                if path.exists() {
                    return Ok(bound);
                }
            }
            Err(err) if tried == TRIES => return Err(format!("bind socket: {err}")),
            Err(_) => tokio::time::sleep(BETWEEN).await,
        }
    }
    Err("bind socket: the socket keeps being removed".to_owned())
}

#[cfg(test)]
#[path = "tests/bind.rs"]
mod tests;
