//! How a text from a model, a tool or a file is drawn: Markdown with its code blocks, callouts and Mermaid
//! diagrams, under the host's verdicts on links and images.
//!
//! Purpose: one look and one policy for the transcript and the File slot.
//! Owner: shared by the modules (FUG-496).
//! Callers: `fugue-modules/session` and the Code module.

mod alerts;
mod code_copy;
mod diagram_block;
mod diagram_size;
mod diagram_view;
mod diagram_viewer;
mod fences;
mod images;
mod links;
mod md_alert;
mod md_blocks;

pub use code_copy::{CodeCopy, HoldFn};
pub use images::ImageContext;
pub use links::{is_openable, is_public_https, markdown as text_view, open_public};
pub use md_blocks::{markdown, MdBlocks};
