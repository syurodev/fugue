//! How a text from a model, a tool or a file is drawn: Markdown with its code blocks, callouts and Mermaid
//! diagrams, under the host's verdicts on links and images.
//!
//! Purpose: one look and one policy for every view that draws such text.
//! Owner: shared by the modules (FUG-496).
//! Callers: `fugue-modules/session`.

mod alerts;
mod anchors;
mod answer;
mod code_copy;
mod depth;
mod diagram_block;
mod diagram_size;
mod diagram_view;
mod diagram_viewer;
mod fences;
mod file_menu;
mod file_refs;
#[cfg(test)]
mod gate_draw_tests;
#[cfg(test)]
mod gate_tests;
mod html;
mod images;
mod judged;
mod linking;
mod links;
mod md_alert;
mod md_blocks;
#[cfg(test)]
mod painter_tests;
mod parts;
mod pieces;
#[cfg(test)]
mod source_tests;

pub use anchors::fragment;
pub use answer::{answer, Answer, Answered};
pub use code_copy::{confirmation, CodeCopy, HoldFn, HEADER_H};
pub use file_menu::{file_tip, menu_on_key, menu_on_press};
pub use file_refs::{named_by, FileTarget, MenuAsk, OpenFile};
pub use images::ImageContext;
pub use linking::{forget_linked, linked_locks};
pub use links::{is_public_https, open_public, open_web, Follow};
pub use md_blocks::{markdown, MdBlocks};
pub use pieces::{piece_of, read_pieces, Piece, Read, Refusal};
