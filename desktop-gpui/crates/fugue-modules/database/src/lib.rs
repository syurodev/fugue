//! The Database module: the connections of the workspace with their tree, in the sidebar (FUG-529), and the
//! Database slot with the form of one connection and its test (FUG-530).
//!
//! - `DatabaseSlot` is an `Entity` that observes the store's `DatabaseStore`; it shows the start page or the form,
//!   never both, and never sees the host link or a wire type.
//! - `DatabaseTree` is the view the sidebar places. What opens in the slot it asks the window for (`TreeEvent`).
//!   What it lists is made by pure functions with unit tests (`tree/build.rs`, `tree/catalog.rs`).
//! - What is pure has unit tests and no GPUI: the draft and its rules (`draft`, `url`, `sending`), its validation
//!   (`validate`), the schema filter (`schema_filter`) and the lines of a test (`steps`). An engine is a row of
//!   `engines`.
//! - The form's fields are named in `fields`, and one function (`Draft::apply`) changes a setting, so that the
//!   agent UI layer can later fill the form the way a person does.
//! - A password is typed into a masked input and becomes a `SecretText` when sent; it is never in the draft.
//! - `DatabaseSlot` is the `AgentScreen` of `database.connection` (FUG-520): `slot/agent.rs` takes a request,
//!   `agent` says what the form takes of a draft and `form/agent.rs` what the page says and drops of it.
//!
//! Purpose: draw what `fugue-store` holds for database connections and hand the user's gestures back to the store.
//! Owner: the database module (FUG-529, FUG-530).
//! Callers: `fugue-app`.

mod agent;
mod chip;
mod delete;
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
mod table;
mod tree;
mod url;
mod validate;
mod words;

pub use slot::{DatabaseSlot, SlotEvent};
pub use table::{TableGridSource, TableTabs, TableTarget};
pub use tree::{DatabaseTree, TreeEvent, TreeTarget};
