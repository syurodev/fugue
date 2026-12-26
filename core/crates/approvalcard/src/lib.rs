//! Purpose: the approval card of a pending request: which answers it offers, how loud each button
//! is, its risk, and a display-safe preview of the input. A client only draws it. The Rust port
//! of the `approval_card*.go` files of `internal/app`, stricter than them
//! (docs/adr/0014-core-interactions-stricter.md).
//! Owner: interaction (FUG-623).
//! Callers: the interaction service of the host.
//!
//! The card shows the command as it is: nothing is masked, because masking could hide part of
//! what is approved. So a card and a view are content, and neither has a `Debug`. What could make
//! the text read differently from what runs is shown as an escape and flagged; what is cut is
//! said to be cut. Every action is built from what the request offers: the owner's own check of
//! an answer does not depend on the card.

mod actions;
mod card;
mod escape;
mod form;
mod json;
mod model;
mod preview;
mod risk;
mod spoof;
mod unicode;
mod view;

pub use card::{build_card, build_cards};
pub use model::{ApprovalCard, CardAction, CardPreview, CardRisk, QuestionForm, QuestionFormOption, SecretForm};
pub use view::{View, ViewOption, ViewQuestion};

/// The most bytes of the preview text, after escaping.
pub const PREVIEW_MAX_BYTES: usize = 8 << 10;
/// The most bytes of the full input, after escaping.
pub const FULL_INPUT_MAX_BYTES: usize = 256 << 10;
/// What the cards of one list response may hold; past it a request still lists, without its full
/// input.
pub const RESPONSE_BUDGET_BYTES: usize = 24 << 20;
/// The most bytes of the summary and the prompt.
const TEXT_MAX_BYTES: usize = 2 << 10;
/// The most bytes of the title and of labels.
const SHORT_MAX_BYTES: usize = 128;
/// The most bytes of an explanation and of an option label.
const EXPLAIN_MAX_BYTES: usize = 256;

#[cfg(test)]
mod tests;
