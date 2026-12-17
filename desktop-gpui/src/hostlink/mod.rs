//! The Rust hostlink: a read-only Host API client (FUG-383), ported from `desktop/src/hostlink` and the
//! Go `pkg/client`. It runs on its own thread with a tokio runtime and talks to the UI through two
//! channels, so the UI thread never waits on the socket.

mod allowlist;
mod client;
mod discovery;
mod envelope;
mod error;
mod model;
pub mod pb;
mod topics;
mod transport;
mod trust;
mod wire;
mod worker;

use std::io;
use std::time::Duration;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub use model::{Entry, LinkState, Live, Workspace};
pub use pb::vendors::VendorSession;

/// What the UI asks of the link. All are reads.
pub enum Command {
    /// Connect again after a failure.
    Retry,
    /// Load and follow this session's transcript.
    Select(String),
    /// Load the page of items older than `before_sequence` for the selected session.
    LoadOlder { session_id: String, before_sequence: u64 },
}

/// What the link tells the UI.
pub enum Update {
    Link(LinkState),
    Sessions { sessions: Vec<VendorSession>, workspaces: Vec<Workspace> },
    Page { session_id: String, before_sequence: u64, entries: Vec<Entry>, has_more: bool, took: Duration },
    PageFailed { session_id: String },
    Live { session_id: String, live: Live },
}

#[derive(Clone)]
pub struct Handle {
    commands: UnboundedSender<Command>,
}

impl Handle {
    /// A handle whose commands go nowhere, for when the link thread could not start.
    pub fn closed() -> Self {
        Self { commands: unbounded_channel().0 }
    }

    pub fn send(&self, command: Command) {
        // A closed channel means the link thread is gone with the app; there is nothing to tell.
        let _ = self.commands.send(command);
    }
}

/// Starts the link thread. The receiver yields updates until the thread ends.
pub fn spawn() -> io::Result<(Handle, UnboundedReceiver<Update>)> {
    let (commands, command_rx) = unbounded_channel();
    let (update_tx, updates) = unbounded_channel();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    std::thread::Builder::new().name("hostlink".into()).spawn(move || runtime.block_on(worker::run(command_rx, update_tx)))?;
    Ok((Handle { commands }, updates))
}
