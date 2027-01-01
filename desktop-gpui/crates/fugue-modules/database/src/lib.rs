//! The Database module: the start screen of the Database slot, with the connections of the workspace, and the form
//! of one connection with its test (FUG-530).
//!
//! - `DatabaseSlot` is an `Entity` that observes the store's `DatabaseStore`; it shows the list or the form, never
//!   both, and never sees the host link or a wire type.
//! - What is pure has unit tests and no GPUI: the draft and its rules (`draft`, `url`, `sending`), its validation
//!   (`validate`), the schema filter (`schema_filter`) and the lines of a test (`steps`). An engine is a row of
//!   `engines`.
//! - The form's fields are named in `fields`, and one function (`Draft::apply`) changes a setting, so that the
//!   agent UI layer can later fill the form the way a person does.
//! - A password is typed into a masked input and becomes a `SecretText` when sent; it is never in the draft.
//!
//! Purpose: draw what `fugue-store` holds for database connections and hand the user's gestures back to the store.
//! Owner: the database module (FUG-530).
//! Callers: `fugue-app`.

mod chip;
mod draft;
mod engines;
mod fields;
mod form;
mod schema_filter;
mod secret_state;
mod sending;
mod slot;
mod start;
mod steps;
mod url;
mod validate;
mod words;

pub use slot::DatabaseSlot;
