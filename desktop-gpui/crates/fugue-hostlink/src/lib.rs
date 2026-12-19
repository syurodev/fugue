//! The Rust hostlink: a Host API client (FUG-383; reads, plus the accounts writes of FUG-390 and the vault writes of FUG-400), ported from `desktop/src/hostlink` and the
//! Go `pkg/client`. It runs on its own thread with a tokio runtime and talks to the UI through two
//! channels, so the UI thread never waits on the socket.
//!
//! Purpose: discovery, trust, transport, envelope and wire, the RPC allowlist with its size caps, the typed
//! client over method descriptors, the topic router and subscription manager, the generated protobuf
//! types, the worker thread and the host models. It has no GPUI.
//! Owner: the hostlink (FUG-383, FUG-389, FUG-400).
//! Callers: `fugue-store`, `fugue-native`.

mod accounts;
mod accounts_link;
mod allowlist;
mod approvals;
mod approvals_form;
mod approvals_link;
mod client;
mod composer;
mod composer_link;
mod composer_session;
mod discovery;
mod envelope;
mod error;
mod lease;
pub mod methods;
mod model;
pub mod pb;
mod probe;
mod router;
mod rows;
mod rows_link;
mod session_tree;
mod session_tree_link;
mod subscriptions;
pub mod topics;
mod transport;
mod trust;
mod vault;
mod vault_link;
mod wire;
mod worker;

use std::io;
use tokio::sync::mpsc::{channel, unbounded_channel, Receiver, UnboundedSender};

pub use accounts::{Account, AccountsUpdate, LoginCode, LoginProgress, QuotaWindow, RpcFailure};
pub use accounts_link::AccountsCommand;
pub use approvals::{
    full_input_of, ltr, AnswerSpec, Card, CardAction, Emphasis, Pending, Preview, Request as ApprovalRequest, Risk, RiskTone,
};
pub use approvals_form::{
    CardKind, QuestionForm, QuestionOption, QuestionReply, QuestionsKey, QuestionsSpec, Requirement, SaveTarget, SecretForm, SecretReply,
};
pub use approvals_link::{refused as approvals_refused, ApprovalsCommand, ApprovalsUpdate};
pub use client::HostClient;
pub use composer::{prompt_fits, Choice, Draft, Level, Mode, ModeChip, ModelGroup, ModelRow, StartSpec, MAX_PROMPT_BYTES};
pub use composer_link::{refused as composer_refused, start_send_id, ComposerCommand, ComposerUpdate, Started, Write};
pub use composer_session::{Enter, QueuedPrompt, SessionComposer, SessionInfo};
pub use error::{HostError, LinkError, UntrustedReason};
pub use lease::{retry_delay, BackgroundLease};
pub use model::{Delta, Entry, LinkState, Live, Workspace};
pub use probe::{data_dir, Prober, ENV_DATA_DIR};
pub use rows::{FullText, ItemText, RowsCommand, RowsRequest, RowsUpdate, RowsWindow};
pub use session_tree::{NodeKind, RowState, SessionTree, TreeNode, TreeRequest, TreeRow, TreeUpdate, VendorKind};
pub use session_tree_link::TreeCommand;
pub use vault::{
    NewSecret, RecoveryKey, Secret, SecretScope, SecretText, SetupOutcome, VaultFailure, VaultStatus, VaultUpdate, STATE_LOCKED,
    STATE_NOT_CONFIGURED, STATE_UNLOCKED,
};
pub use vault_link::VaultCommand;

/// How many updates may wait for the UI thread before live items are coalesced into a resubscribe.
const UPDATE_QUEUE: usize = 1024;

/// What the UI asks of the link. The session commands are reads; the accounts ones also write (sign in).
pub enum Command {
    /// Connect again after a failure.
    Retry,
    /// Load and follow this session's transcript.
    Select(String),
    /// A transcript read: a rows window or the text of one item (FUG-409).
    Rows(RowsCommand),
    /// A module's command: the Accounts module's calls.
    Accounts(AccountsCommand),
    /// The Vault module's calls: status, setup, unlock, lock and the secret list and writes.
    Vault(VaultCommand),
    /// The session tree's reads: the workspaces and one workspace's tree (FUG-406).
    SessionTree(TreeCommand),
    /// The composer's reads and writes (FUG-413): the draft, what a session may do, and send, steer, interrupt.
    Composer(ComposerCommand),
    /// The approvals' read and answer (FUG-416).
    Approvals(ApprovalsCommand),
}

/// What the link tells the UI.
pub enum Update {
    Link(LinkState),
    /// The answer to a transcript read.
    Rows(RowsUpdate),
    Live {
        session_id: String,
        live: Live,
    },
    /// A change to the accounts: from a topic or the answer to a command.
    Accounts(AccountsUpdate),
    /// A change to the vault: from the `vault` topic's re-read or the answer to a command.
    Vault(VaultUpdate),
    /// A signal from a topic or the answer to a tree read.
    Tree(TreeUpdate),
    /// The answer to a composer read or write.
    Composer(ComposerUpdate),
    /// A signal from the `interaction` topic or the answer to an approvals read or answer.
    Approvals(ApprovalsUpdate),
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

    /// False when the link thread is gone (it never started, or the app is closing): the command went nowhere.
    pub fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }
}

/// Starts the link thread. The receiver yields updates until the thread ends.
pub fn spawn() -> io::Result<(Handle, Receiver<Update>)> {
    // Commands are unbounded on purpose: they come from user gestures (a click, a scroll step that asks
    // for one page at a time), never from the host. Updates are bounded because host events feed them.
    let (commands, command_rx) = unbounded_channel();
    let (update_tx, updates) = channel(UPDATE_QUEUE);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    std::thread::Builder::new()
        .name("hostlink".into())
        .spawn(move || runtime.block_on(worker::run(command_rx, worker::Updates::new(update_tx))))?;
    Ok((Handle { commands }, updates))
}
