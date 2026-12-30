//! What the composer's transitions hand back besides a redraw (FUG-413, FUG-435): the write in flight, the call a transient
//! failure may repeat, the effect of an answer, and the hand-off of a draft's first send to its new session.

use fugue_hostlink::{ComposerCommand, Write};

use crate::attach_model::Tray;
use crate::composer_resend::Call;
use crate::composer_stop::Delivery;

/// The write in flight for a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Send,
    Steer,
    Queue,
    Start,
    Interrupt,
    BackgroundTask,
    StopTask,
    CancelQueued,
    CancelPrompts,
    /// The context panel's Compact: it carries no text of the input.
    Compact,
    /// The stopped banner's Resume and Close.
    Resume,
    Close,
    SetMode,
    SetModel,
    SetEffort,
}

impl From<Write> for Op {
    fn from(write: Write) -> Self {
        match write {
            Write::Send => Self::Send,
            Write::Steer => Self::Steer,
            Write::QueuePrompt => Self::Queue,
            Write::CancelPrompts => Self::CancelPrompts,
            Write::Compact => Self::Compact,
            Write::Interrupt => Self::Interrupt,
            Write::BackgroundTask => Self::BackgroundTask,
            Write::StopTask => Self::StopTask,
            Write::CancelQueued => Self::CancelQueued,
            Write::Resume => Self::Resume,
            Write::Close => Self::Close,
            Write::SetMode => Self::SetMode,
            Write::SetModel => Self::SetModel,
            Write::SetEffort => Self::SetEffort,
        }
    }
}

pub(crate) struct Inflight {
    pub(crate) op: Op,
    /// The prompt of a send, steer or start; empty for the others.
    pub(crate) text: String,
    /// The files that went with it: they leave when the host takes it.
    pub(crate) files: Vec<u64>,
    /// The call as it left, while it may be repeated by itself (`composer_resend.rs`).
    pub(crate) call: Option<Call>,
    /// The repeats made so far.
    pub(crate) resends: u8,
    /// A first send repeated for a session whose input already holds other things: `text` goes back to it only if the
    /// send fails.
    pub(crate) held_back: bool,
    /// Whether its host took files by their path, as it was when the write left: the answer may come when another
    /// target is shown, and a repeat must compose the same text.
    pub(crate) references: bool,
}

/// The call a transient failure may repeat under the same command id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Retry {
    pub(crate) key: String,
    pub(crate) op: Op,
    pub(crate) text: String,
    /// The files that went with the call: a repeat under the same id must send the same ones.
    pub(crate) files: Vec<u64>,
    pub(crate) command_id: String,
    /// The first send's id of a start; empty for the others.
    pub(crate) send_id: String,
    /// A draft's first send the session's composer repeats by itself as it takes over.
    pub(crate) send_now: Option<Call>,
}

/// What an answer asks the store to do besides drawing.
#[derive(Debug, Default)]
pub struct Effect {
    /// The host accepted this text (trimmed) for this key: the view empties its input if it shows the key and still
    /// holds exactly that text.
    pub clear: Option<(String, String)>,
    /// The host accepted text that was held back from its input: only the stored copy goes, unless the user typed
    /// for the key since.
    pub sent_held: Option<(String, String)>,
    /// Open this session (a draft started one).
    pub select: Option<String>,
    /// A started session whose first send failed: what its own composer must take over.
    pub handoff: Option<Handoff>,
    pub commands: Vec<ComposerCommand>,
    /// A write the host is still doing, to send again as it is: it stays in flight.
    pub resend: Option<ComposerCommand>,
    /// Text held back from a session's input (`Inflight::held_back`) that goes back to it now: its send failed.
    pub restore: Option<(String, String)>,
}

/// A draft started a session but its first send failed: the text, the failure and the call to repeat move from the
/// draft's composer to the session's own, where one more Enter sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handoff {
    pub session_id: String,
    pub(crate) text: String,
    pub(crate) error: Option<(String, String)>,
    /// The host's sentence for `error`, if it sent one.
    pub(crate) said: Option<(String, String)>,
    pub(crate) retry: Option<Retry>,
    pub(crate) files: Tray,
    /// The Send that may still be on its way, which Stop is offered for.
    pub(crate) delivery: Option<Delivery>,
}
