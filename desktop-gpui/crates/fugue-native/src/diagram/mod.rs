//! Mermaid diagrams are drawn by a child process (FUG-701): the app's own program with [`CHILD_ARGUMENT`]. A diagram's
//! source comes from a model, so it is parsed and drawn where it can take neither the app's memory nor the app down.
//!
//! The child is given an empty environment (but `HOME`, for the system fonts), `/` as its directory, the request on
//! its input and nowhere to write but its output. Its limits: `child.rs`; the parent's: `parent.rs`.

mod child;
mod parent;
mod render;
#[cfg(test)]
mod tests;
mod wire;

pub use child::run as run_child;
pub use parent::Renderer;
pub use wire::{write_request, Failure, Palette, Picture, Request, CHILD_ARGUMENT, MAX_SOURCE_BYTES};
