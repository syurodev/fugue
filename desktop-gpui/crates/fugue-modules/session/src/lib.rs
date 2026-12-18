//! The session module's views: the transcript rows, the link and image policy, the composer and the
//! session list.
//!
//! Purpose: draw what `fugue-store` holds for sessions and hand the user's gestures back to the caller.
//! Owner: the session module (FUG-389).
//! Callers: `fugue-app`.

mod composer;
mod links;
mod row;
mod row_diff;
mod row_markdown;
mod row_plain;
mod row_tool;
mod row_user;
mod session_list;
mod transcript_view;

pub use composer::{floating, Composer};
pub use session_list::{OnPick, SessionList};
pub use transcript_view::TranscriptView;
