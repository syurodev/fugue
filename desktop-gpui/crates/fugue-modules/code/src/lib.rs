//! The Code module (FUG-496): the files of one workspace in tabs, each read from the host, shown read-only.
//!
//! Purpose: the Code slot: its tabs, its path line and the file in view. The file's text is untrusted.
//! Owner: the code module (FUG-496).
//! Callers: `fugue-app`.

mod body;
mod slot;
mod tabs;
mod words;

pub use slot::{CodeAction, CodeSlot};
