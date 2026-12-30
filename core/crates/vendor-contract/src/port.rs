//! The adapter and session ports, what crosses them and the input rules every adapter shares. The
//! process half of an adapter implements these (FUG-618 for Claude).

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_process::{Identity, StopProof};
use futures::future::BoxFuture;
use tokio_util::sync::CancellationToken;

use crate::attachment::Attachment;
use crate::controls::{EffortSwitch, ModeCapability, Model};
use crate::live_controls::Controls;
use crate::observation::{Observation, SlashCommand};

/// What a probe can say about the vendor login without reading vendor credential files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum LoginState {
    #[default]
    Unknown,
    LoggedIn,
    LoggedOut,
}

impl LoginState {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::LoggedIn => "logged_in",
            Self::LoggedOut => "logged_out",
        }
    }
}

/// What the models of an adapter keep of an image, and what one of its lines may carry. An image
/// over it goes as a smaller overview, and its original can be looked at in regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    /// The longest side a model keeps.
    pub long_edge: u32,
    /// The most visual tokens a model keeps of one image, squares of 28 pixels.
    pub patches: u32,
    /// The most bytes of one line to the vendor, attachments in base64 included.
    pub line_bytes: usize,
    /// The most bytes of one region answered to a tool call.
    pub region_bytes: usize,
    /// The longest side the API takes: an image over it must be scaled down.
    pub max_side: u32,
}

/// The room of a line around one file, its note included.
const PER_FILE: usize = 1024;
/// The room around the text and the files.
const ENVELOPE: usize = 1024;

impl ImageLimits {
    /// The base64 bytes that `files` files may take of a line, beside a text of `text` bytes as
    /// written there. The check at attach time and the one at send share it.
    pub fn files_room(&self, text: usize, files: usize) -> Option<usize> {
        self.line_bytes.checked_sub(ENVELOPE.saturating_add(text).saturating_add(files.saturating_mul(PER_FILE)))
    }
}

/// The adapter's declared contract: UI and policy rely only on what is declared here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Capability {
    pub per_request_approval: bool,
    pub block_all_tool_calls: bool,
    pub interrupt: bool,
    pub steer: bool,
    pub resume: bool,
    pub partial_deltas: bool,
    pub vendor_slash_commands: bool,
    pub direct_quota: bool,
    pub model_list: bool,
    pub effort: bool,
    pub image_input: bool,
    /// `None`: images go as they are and no tool looks at them.
    pub images: Option<ImageLimits>,
    pub file_input: bool,
    pub mode: ModeCapability,
    pub effort_switch: Option<EffortSwitch>,
    /// Empty means all of Fugue's levels.
    pub effort_levels: Vec<String>,
    pub live_model_switch: bool,
    pub context_usage: bool,
    pub live_mcp_control: bool,
    pub background_task_control: bool,
}

/// What a probe learned. `path` is the binary the probe ran, so that the spawn runs that file.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct Probe {
    pub path: std::path::PathBuf,
    pub version: String,
    pub login: LoginState,
    /// The vendor says the sign-in is the account's own, not a key or a helper that the
    /// settings or the environment give it. `false` also when it does not say.
    pub own_sign_in: bool,
    pub capability: Capability,
}

/// The vendor account to run: the default home when `config_dir` is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountHome {
    /// `CLAUDE_CONFIG_DIR` or `CODEX_HOME` of an extra account.
    pub config_dir: String,
}

/// Who initiated a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum InputOrigin {
    #[default]
    Unset,
    User,
    Fugue,
}

/// One user input: a message, or a slash command when it starts with `/`.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct Input {
    pub text: String,
    pub origin: InputOrigin,
    /// The images and PDFs the adapter carries itself; text files are already inlined.
    pub attachments: Vec<Attachment>,
}

/// A running turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct TurnRef {
    pub id: String,
}

/// The user's answer to a relayed request.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct Decision {
    pub allow: bool,
    pub message: String,
    pub answers: std::collections::BTreeMap<String, Vec<String>>,
    pub cancelled: bool,
    /// The host never obtained a decision: the vendor gets a fixed error.
    pub failed: bool,
    /// With `allow`: grant the tool for the rest of the vendor session.
    pub allow_session: bool,
}

/// Says, right before the answer is written, whether it may still be delivered.
pub type Admit = Box<dyn FnOnce() -> bool + Send>;

/// Why a session is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum CloseReason {
    UserRequest,
    HostStop,
    ActorFailure,
    VendorExit,
}

impl CloseReason {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserRequest => "user_request",
            Self::HostStop => "host_stop",
            Self::ActorFailure => "actor_failure",
            Self::VendorExit => "vendor_exit",
        }
    }
}

/// How a session process ended. The tail is raw vendor stderr: redact and bound it before use.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct ExitStatus {
    pub code: Option<i32>,
    pub stderr_tail: Secret<Vec<u8>>,
}

/// What a session needs to be started. The process half adds nothing secret to argv.
#[derive(Clone, Default)]
#[allow(missing_docs)]
pub struct StartSpec {
    pub session_id: String,
    pub cwd: std::path::PathBuf,
    pub home: AccountHome,
    pub model: String,
    pub effort: String,
    pub resume_session_id: String,
    pub permission_mode: String,
    pub has_title: bool,
    /// The stored subagent items of a resumed session, decrypted: memory only.
    pub subagents: Vec<fugue_transcript::Item>,
    /// Reaches the vendor process as [`SESSION_TOKEN_ENV`] only.
    pub session_token: Secret<String>,
    /// `fugue mcp-bridge`: the binary and the host socket, host values only.
    pub bridge_binary: String,
    pub bridge_socket: String,
    pub bridge_pre_approved: Vec<String>,
    pub memory_max: String,
    pub cpu_weight: u32,
}

/// The one variable that carries the session token into a vendor process.
pub const SESSION_TOKEN_ENV: &str = "FUGUE_SESSION_TOKEN";

/// Which processes belong to one vendor session, known from the spawn on. The host refuses those
/// processes as clients of its API, also while the session is still starting: hooks and MCP servers
/// run before the handshake is over. Keeping it does not keep the session alive.
pub trait PeerOwner: Send + Sync {
    /// What a later host start needs to reap this tree.
    fn identity(&self) -> Identity;
    /// Whether `pid` belongs to the session's tree; an unreadable tree is an error and the caller
    /// refuses.
    fn owns_pid(&self, pid: i32) -> Result<bool, Error>;
    /// Whether the containment is verified to hold no live process.
    fn tree_empty(&self) -> Result<bool, Error>;
}

/// Told the owner as soon as the session process has spawned, before the handshake.
pub type Spawned = Box<dyn FnOnce(Arc<dyn PeerOwner>) + Send>;
/// Called right before the session process is spawned, not while the CLI is still probed: the
/// host waits from here until the returned callback has the owner, or is dropped.
pub type Spawning = Box<dyn FnOnce() -> Spawned + Send>;

/// The port every vendor CLI implements. The adapter never writes storage.
pub trait Adapter: Send + Sync {
    /// Runs the vendor's own version and login status commands. Cancelling `cancel` kills them at
    /// once and ends the call: await it rather than drop it, so that nothing outlives the caller.
    fn probe<'a>(&'a self, home: &'a AccountHome, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>>;
    /// [`Adapter::probe`] run in `dir`, as a session started there would read its settings: a key
    /// or a helper that a project gives shows only from inside it.
    fn probe_in<'a>(&'a self, home: &'a AccountHome, dir: &'a Path, cancel: &'a CancellationToken) -> BoxFuture<'a, Result<Probe, Error>>;
    /// Spawns one session process. What `spawning` returns runs once the process exists, also
    /// when the start fails later; it does not run when nothing was spawned.
    fn start<'a>(&'a self, spec: &'a StartSpec, spawning: Spawning) -> BoxFuture<'a, Result<Box<dyn Session>, Error>>;
    /// Stops every session process this adapter started, also one whose start has not answered,
    /// and returns once each stop has ended. The graceful part is cut at `kill_after`: what is
    /// left is killed. Nothing starts afterwards.
    fn shutdown(&self, kill_after: Duration) -> BoxFuture<'_, ()>;
    /// What a session of this adapter offers. Nothing unless the adapter says so.
    fn capability(&self) -> Capability {
        Capability::default()
    }
    /// The models the vendor lists for `home`; an adapter whose capability has no model list
    /// refuses.
    fn list_models<'a>(&'a self, _home: &'a AccountHome) -> BoxFuture<'a, Result<Vec<Model>, Error>> {
        Box::pin(async { Err(Error::new(Code::VendorUnsupported, "the vendor does not list its models")) })
    }
}

/// The most steered messages of one session that may wait for the vendor at once. An adapter
/// follows that many, and the host refuses a further one: none is given up to make room.
pub const MAX_WAITING_STEERS: usize = 256;

/// One running vendor session.
pub trait Session: Send + Sync {
    /// The turn the vendor is running, also while its `send` has not returned yet, so that a stop
    /// can reach it at once.
    fn running_turn(&self) -> Option<TurnRef> {
        None
    }
    /// The turn the vendor runs that it began by itself.
    fn own_turn(&self) -> Option<TurnRef> {
        None
    }
    /// The permission mode the vendor last reported as in effect; empty when it has none.
    fn permission_mode(&self) -> String {
        String::new()
    }
    /// The slash commands the vendor offers in this session.
    fn slash_commands(&self) -> Vec<SlashCommand> {
        Vec::new()
    }
    /// The vault locked (`false`) or opened: while locked no text of an unfinished answer is held.
    fn hold_text(&self, _hold: bool) {}
    /// How the process ended, once it was closed.
    fn exit_status(&self) -> ExitStatus {
        ExitStatus::default()
    }
    /// Delivers one message or slash command and returns the turn.
    fn send(&self, input: Input) -> BoxFuture<'_, Result<TurnRef, Error>>;
    /// Stops the turn.
    fn interrupt<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<(), Error>>;
    /// Sends a message while the turn runs. [`turn_not_running`] and [`session_closed`] mean
    /// that nothing was written to the vendor.
    fn steer<'a>(&'a self, turn: &'a TurnRef, input: Input) -> BoxFuture<'a, Result<String, Error>>;
    /// Answers a relayed request. `admit` is asked once, when the write is next and nothing is
    /// waited for any more; refused, the vendor is told the request failed. Answering a request
    /// the vendor withdrew does nothing and succeeds.
    fn resolve<'a>(&'a self, request_id: &'a str, decision: Decision, admit: Admit) -> BoxFuture<'a, Result<(), Error>>;
    /// Stops the process tree and returns its proof.
    fn close(&self, reason: CloseReason) -> BoxFuture<'_, Result<StopProof, Error>>;
    /// The live controls, when the session has any.
    fn controls(&self) -> Option<&dyn Controls> {
        None
    }
    /// Which processes are this session's.
    fn peer_owner(&self) -> Arc<dyn PeerOwner>;
    /// The observations, once: the host reads them until they end, or the session stops reading
    /// its vendor. A request of the vendor travels only here, so dropping them stops the session.
    fn take_events(&self) -> Option<Box<dyn Events>>;
}

/// The observations of one session, in order.
pub trait Events: Send {
    /// The next one; `None` once the vendor's output ended. It is cancel safe: a future dropped
    /// before it is ready loses no observation.
    fn next(&mut self) -> BoxFuture<'_, Option<Observation>>;
    /// Drops the text held of unfinished answers: the vault locked.
    fn forget_text(&mut self) {}
}

/// Declares the fixed refusals.
macro_rules! refusals {
    ($($(#[$doc:meta])* $name:ident => $code:ident, $text:literal;)+) => {
        $($(#[$doc])* pub fn $name() -> Error { Error::new(Code::$code, $text) })+
    };
}

refusals! {
    /// An operation the capability contract does not offer.
    unsupported => FailedPrecondition, "the vendor adapter does not support this operation";
    /// The `/fugue:` namespace never reaches a vendor.
    fugue_command => InvalidArgument, "the /fugue: command namespace never reaches a vendor";
    /// A turn is already running: turns are never queued implicitly.
    busy => FailedPrecondition, "vendor session has an active turn in progress";
    /// The session process is closed.
    session_closed => FailedPrecondition, "vendor session is closed";
    /// The turn is not running.
    turn_not_running => FailedPrecondition, "turn is not currently active";
    /// No `system/init` within the handshake budget.
    handshake_timeout => DeadlineExceeded, "vendor session handshake timed out waiting for system/init";
}

/// Whether the text addresses Fugue's `/fugue:` namespace, whatever space leads it.
pub fn is_fugue_command(text: &str) -> bool {
    text.trim_start().starts_with("/fugue:")
}

/// The rules of every input: not a Fugue command, and not empty.
pub fn validate_input(input: &Input) -> Result<(), Error> {
    if is_fugue_command(&input.text) {
        return Err(fugue_command());
    }
    if input.text.trim().is_empty() && input.attachments.is_empty() {
        return Err(Error::new(Code::InvalidArgument, "vendor input text is empty"));
    }
    Ok(())
}

impl fmt::Debug for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Input").field("origin", &self.origin).finish_non_exhaustive()
    }
}
