//! The Accounts module: each vendor's account card with its login status and quota, and the sign-in flow.
//! It is the template module (FUG-390): copy it for the next one, and see "How to add a module" in
//! `desktop-gpui/README.md`. The pattern in this crate:
//!
//! - `AccountsView` is an `Entity` that observes the store's `AccountsStore`, reads `state()` in `render`
//!   and calls the store's commands from click handlers. It never sees the hostlink or a wire type.
//! - Presentation rules that are pure (the login chip and its precedence, window labels, tooltips, sign-in
//!   wording, the URL boundary) are plain functions with unit tests, in `chip`, `quota`, `login_text`,
//!   `age` and `vendor` (the sign-in URL check is the store's `login_urls`). The view maps their values to Kit widgets and `ui-kit` tokens.
//! - The only colours are `Tokens` from `ui-kit`; a missing one is added there.
//!
//! Purpose: draw what `fugue-store` holds for accounts and hand the user's gestures back to the store.
//! Owner: the accounts module (FUG-390).
//! Callers: `fugue-app`.

mod age;
mod card;
mod chip;
mod login_block;
mod login_text;
mod quota;
mod quota_view;
mod vendor;
mod view;

pub use view::{refresh_action, AccountsView};
