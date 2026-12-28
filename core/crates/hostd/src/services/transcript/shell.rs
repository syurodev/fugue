//! The command and the output of one stored tool call, for the pass that looks for the pull
//! requests a session created (FUG-685). They are read and dropped; nothing sends them on.
//!
//! Callers: `services::workitems`.

use fugue_platform::errcode::Error;
use fugue_transcript::{Content, Kind};

use super::{content, locked_meanwhile, Transcripts};

/// What one tool call ran and printed. No `Debug`: neither is for a log.
#[derive(Default)]
pub(crate) struct ShellCall {
    /// The tool that was called.
    pub(crate) tool: String,
    pub(crate) input: String,
    pub(crate) output: String,
    /// When the call was stored and when its last revision was: its start and its end.
    pub(crate) started_at: String,
    pub(crate) ended_at: String,
}

/// What reading a tool call gave.
pub(crate) enum Shell {
    Call(ShellCall),
    /// The vault is locked.
    Locked,
    /// What is stored of it does not decode.
    Broken(Error),
}

impl Transcripts {
    /// The tool call `item_id` of `session`. An item that holds no content of a tool call is an
    /// empty one; `Err` is the store's.
    pub(crate) async fn shell_call(&self, session: &str, item_id: &str) -> Result<Shell, Error> {
        let (item, data) = match self.store.read_item(session, item_id).await {
            Ok(found) => found,
            Err(err) if locked_meanwhile(&err) => return Ok(Shell::Locked),
            Err(err) => return Err(err),
        };
        let decoded = match data.as_ref().map(|data| content::decode(Kind::ToolCall, data.reveal())) {
            Some(Ok(decoded)) => decoded,
            Some(Err(err)) => return Ok(Shell::Broken(err)),
            None => None,
        };
        Ok(Shell::Call(match decoded {
            Some(Content::ToolCall(call)) => ShellCall {
                tool: item.metadata.tool,
                input: call.input,
                output: call.output,
                started_at: item.created_at,
                ended_at: item.updated_at,
            },
            _ => ShellCall::default(),
        }))
    }
}
