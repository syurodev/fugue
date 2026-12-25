//! What a composer shows and does: the host decides, so every client draws the same answer. The
//! texts are fixed here; vendor names and ids are data to show, never text to act on.

mod action;
mod attachments;
mod chips;
mod commands;
mod draft;
mod menu;
mod stopped;

pub use action::*;
pub use attachments::*;
pub use chips::*;
pub use commands::*;
pub use draft::*;
pub use menu::*;
pub use stopped::*;
