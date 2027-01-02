//! The Rust hostlink: a Host API client (FUG-383; reads, plus the accounts writes of FUG-390, the vault writes of FUG-400 and the settings of FUG-427), ported from `desktop/src/hostlink` and the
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
mod agent;
mod agent_link;
mod agent_wire;
mod allowlist;
mod approvals;
mod approvals_form;
mod approvals_link;
mod client;
mod code;
mod code_link;
mod code_marks;
mod composer;
mod composer_files;
mod composer_link;
mod composer_menu;
mod composer_session;
mod composer_switch;
mod controls;
mod controls_link;
mod database;
mod database_calls;
mod database_catalog;
mod database_link;
mod database_schema;
mod database_settings;
mod database_table;
mod database_table_calls;
mod detail;
mod detail_map;
mod discovery;
mod effective_config;
mod envelope;
mod error;
mod follow;
mod image;
mod layout;
mod layout_link;
mod lease;
pub mod methods;
mod model;
pub mod pb;
mod preferences;
mod preferences_link;
mod probe;
mod pulls;
mod recovery;
mod redacted;
mod router;
mod rows;
mod rows_link;
#[cfg(test)]
mod rows_plan_tests;
mod session_tree;
mod session_tree_link;
mod sidebar_view;
mod subagents;
mod subagents_link;
mod subscriptions;
pub mod topics;
mod transport;
#[cfg(test)]
mod transport_untimed_tests;
mod trust;
mod vault;
mod vault_link;
mod wire;
mod worker;
mod workspace_config;
mod workspace_config_link;

use std::io;
use tokio::sync::mpsc::{channel, unbounded_channel, Receiver, UnboundedSender};

pub use accounts::{Account, AccountsUpdate, LoginCode, LoginProgress, QuotaWindow, RpcFailure};
pub use accounts_link::AccountsCommand;
pub use agent::{AgentAction, AgentEffect, AgentField, AgentFieldKind, AgentFieldRole, AgentLoad, AgentRequest, AgentValue};
pub use agent_link::{AgentCommand, AgentUpdate, VaultEpoch};
pub use approvals::{
    full_input_of, ltr, AnswerSpec, Card, CardAction, Emphasis, Pending, Preview, Request as ApprovalRequest, Risk, RiskTone,
};
pub use approvals_form::{
    CardKind, QuestionForm, QuestionOption, QuestionReply, QuestionsKey, QuestionsSpec, Requirement, SaveTarget, SecretForm, SecretReply,
};
pub use approvals_link::{refused as approvals_refused, ApprovalsCommand, ApprovalsUpdate};
pub use client::HostClient;
pub use code::{FileAt, FileBody, FileRead, LinkVerdict, MAX_CODE_PATH_BYTES, MAX_CODE_TEXT_BYTES, MAX_WATCHED_FILES};
pub use code_link::{CodeCommand, CodeUpdate};
pub use code_marks::{ChangeKind, LineChange, LineMarks, MarksAsk, MAX_LINE_CHANGES};
pub use composer::{prompt_fits, Choice, Draft, EffortChip, Level, Mode, ModeChip, ModelGroup, ModelRow, StartSpec, MAX_PROMPT_BYTES};
pub use composer_files::{
    FileCandidate, FileKind, FileVerdict, PathRef, Upload, MAX_CHECK_FILES, MAX_FILE_BYTES, MAX_FILE_FIELD_BYTES, MAX_REFERENCE_TOTAL_BYTES,
};
pub use composer_link::{refused as composer_refused, start_send_id, ComposerCommand, ComposerUpdate, Started, Write};
pub use composer_menu::{
    CommandGroup, CommandMenu, CommandQuery, CommandRow, DirItem, Found, FoundPath, MenuAnswer, MenuRead, MAX_MENU_QUERY_BYTES,
};
pub use composer_session::{Enter, QueuedPrompt, SessionComposer, SessionInfo, StoppedNotice};
pub use controls::{
    CallbackUrl, ContextCategory, ContextUsage, McpAuth, McpServer, McpState, MAX_CALLBACK_URL_BYTES, MAX_CONTEXT_CATEGORIES,
    MAX_MCP_SERVERS,
};
pub use controls_link::{refused as controls_refused, ControlFailure, ControlsCommand, ControlsUpdate};
pub use database::{DbConnection, DbListing, DbParsedUrl, DbSshChoice};
pub use database_calls::{DbNodeRead, DbSave, DbSecrets};
pub use database_catalog::{
    DbIdent, DbNodeContent, DbObject, DbObjectKind, DbSchema, DbStep, DbStepStatus, DbTestResult, DbTestStep, DbWarning, DbWarningCode,
};
pub use database_link::{DatabaseCommand, DatabaseUpdate};
pub use database_schema::{DbColumn, DbForeignKey, DbIndex, DbKey, DbTableDescription};
pub use database_settings::{DbAuth, DbEngine, DbSaveMode, DbScope, DbSslMode};
pub use database_table::{
    DbBrowseRequest, DbBrowseResponse, DbCountResult, DbFkJump, DbResult, DbResultColumn, DbRow, DbStatementError, DbValue, DbValueKind,
};
pub use detail::{
    DetailBody, DetailCut, DetailEntry, DetailLabels, DetailText, DiffBody, DiffFile, DiffHunk, DiffLine, DiffLineKind, EntriesBody,
    FetchedBody, ItemDetail, JiraBody, McpErrorBody, TableBody, TableCell, TableCellKind, TerminalBody, TerminalSpan, CODE_ITEM_NOT_FOUND,
    CODE_ITEM_NOT_OPENABLE,
};
pub use effective_config::{EffectiveConfig, EffectiveRow, Tier};
pub use error::{HostError, LinkError, UntrustedReason};
pub use follow::{FollowRefused, MAX_FOLLOWED};
pub use image::{
    ImagePayload, MAX_ATTACHMENT_IMAGE_BYTES, MAX_IMAGE_BYTES, MAX_IMAGE_PATH_BYTES, MAX_IMAGE_SIDE, MAX_IMAGE_SRC_BYTES,
    MAX_MESSAGE_ATTACHMENTS,
};
pub use layout::{
    SavedLayout, CODE_CONFLICT as LAYOUT_CONFLICT, CODE_TOO_LARGE as LAYOUT_TOO_LARGE, MAX_LAYOUT_READ_BYTES, MAX_LAYOUT_WRITE_BYTES,
};
pub use layout_link::{LayoutCommand, LayoutUpdate};
pub use lease::{retry_delay, BackgroundLease};
pub use model::{Delta, Entry, LinkState, Live, Workspace};
pub use preferences::{
    normalize_ui_scale, zoom_in, zoom_out, Guard as PreferencesGuard, PreferenceChange, Preferences, ThemeMode,
    CODE_CONFLICT as PREFERENCES_CONFLICT, CODE_HIGHER_SCHEMA as PREFERENCES_HIGHER_SCHEMA, CODE_UNREADABLE as PREFERENCES_UNREADABLE,
    DEFAULT_UI_SCALE, MAX_PREFERENCES_BYTES, UI_SCALES,
};
pub use preferences_link::{PreferencesCommand, PreferencesUpdate};
pub use probe::{data_dir, Prober, ENV_DATA_DIR};
pub use pulls::{PullRequest, PullState, SessionPulls};
pub use recovery::Recovery;
pub use rows::{FullText, ItemText, RowsCommand, RowsRequest, RowsUpdate, RowsWindow};
pub use session_tree::{NodeKind, RowState, SessionTree, TreeNode, TreeRequest, TreeRow, TreeUpdate, VendorKind};
pub use session_tree_link::TreeCommand;
pub use sidebar_view::{Recency, SessionOrder, SidebarView};
pub use subagents::{
    SubagentAvatar, SubagentList, SubagentNowBar, SubagentRowsPage, SubagentRun, SubagentWording, SubagentsCommand, SubagentsUpdate,
    MAX_SUBAGENT_RUNS,
};
pub use trust::host_file_left;
pub use vault::{
    NewSecret, RecoveryKey, Secret, SecretScope, SecretText, SetupOutcome, VaultFailure, VaultStatus, VaultUpdate, STATE_LOCKED,
    STATE_NOT_CONFIGURED, STATE_UNLOCKED,
};
pub use vault_link::VaultCommand;
pub use workspace_config::{
    ConfigError, ConfigIssue, PendingPolicy, PolicyChange, RawToml, WorkspaceDetail, WorkspaceSummary, CODE_CONFIG_TOO_LARGE,
    CODE_UNREADABLE as WORKSPACE_CONFIG_UNREADABLE, MAX_CONFIG_BYTES, MAX_SAVE_BYTES,
};
pub use workspace_config_link::{Decision, SaveOutcome, WorkspaceConfigCommand, WorkspaceConfigUpdate};

/// How many updates may wait for the UI thread before live items are coalesced into a resubscribe.
const UPDATE_QUEUE: usize = 1024;

/// What the UI asks of the link. The session commands are reads; the accounts ones also write (sign in).
pub enum Command {
    /// Connect again after a failure.
    Retry,
    /// The whole set of sessions to follow (FUG-435): the link opens the topics of each one added and closes those of
    /// each one removed. A set over `MAX_FOLLOWED` is refused with `Update::FollowRefused`.
    Follow(Vec<String>),
    /// A transcript read: a rows window or the text of one item (FUG-409).
    Rows(RowsCommand),
    /// Subagent list and run transcript reads (FUG-555).
    Subagents(SubagentsCommand),
    /// A module's command: the Accounts module's calls.
    Accounts(AccountsCommand),
    /// The Vault module's calls: status, setup, unlock, lock and the secret list and writes.
    Vault(VaultCommand),
    /// The Database module's connections, tree and test (FUG-528).
    Database(DatabaseCommand),
    /// The session tree's reads: the workspaces and one workspace's tree (FUG-406).
    SessionTree(TreeCommand),
    /// The composer's reads and writes (FUG-413): the draft, what a session may do, and send, steer, interrupt.
    Composer(ComposerCommand),
    /// A running session's context usage and MCP servers (FUG-581).
    Controls(ControlsCommand),
    /// The approvals' read and answer (FUG-416).
    Approvals(ApprovalsCommand),
    /// The desktop preferences' read and theme write (FUG-427).
    Preferences(PreferencesCommand),
    /// The workspace configuration's reads and writes (FUG-427).
    WorkspaceConfig(WorkspaceConfigCommand),
    /// The window's saved slot layout: its read and its write (FUG-436).
    Layout(LayoutCommand),
    /// The Code module's reads and the files it watches (FUG-496).
    Code(CodeCommand),
    /// What an agent asks the app to show: the window's watch, one waiting request, and the no (FUG-514).
    Agent(AgentCommand),
}

/// What the link tells the UI.
pub enum Update {
    Link(LinkState),
    /// The answer to a read of the Code module, or a watched file that changed (FUG-496).
    Code(CodeUpdate),
    /// The set of sessions to follow was refused as too large; the followed set did not change.
    FollowRefused(FollowRefused),
    /// The answer to a transcript read.
    Rows(RowsUpdate),
    /// The answer to a subagent list or transcript rows read (FUG-555).
    Subagents(SubagentsUpdate),
    Live {
        session_id: String,
        live: Live,
    },
    /// A change to the accounts: from a topic or the answer to a command.
    Accounts(AccountsUpdate),
    /// A change to the vault: from the `vault` topic's re-read or the answer to a command.
    Vault(VaultUpdate),
    /// The answer to a Database command (FUG-528).
    Database(DatabaseUpdate),
    /// A signal from a topic or the answer to a tree read.
    Tree(TreeUpdate),
    /// The answer to a composer read or write.
    Composer(ComposerUpdate),
    /// The answer to a session controls read or write.
    Controls(ControlsUpdate),
    /// A signal from the `interaction` topic or the answer to an approvals read or answer.
    Approvals(ApprovalsUpdate),
    /// The answer to a preferences read or write.
    Preferences(PreferencesUpdate),
    /// The answer to a workspace configuration read or write.
    WorkspaceConfig(WorkspaceConfigUpdate),
    /// The answer to a layout read or write.
    Layout(LayoutUpdate),
    /// A request of an agent, for one window (FUG-514).
    Agent(AgentUpdate),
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

    /// A handle whose commands wait in the returned receiver: the scripted demo answers them, and tests see what was sent.
    pub fn watched() -> (Self, tokio::sync::mpsc::UnboundedReceiver<Command>) {
        let (commands, receiver) = unbounded_channel();
        (Self { commands }, receiver)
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
