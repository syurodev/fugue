//! The Settings module: `SettingsView`, the content of the auxiliary Settings window (General, Workspaces, Host
//! and Background), drawn with the Kit's shared primitives and holding no window chrome. The window, its
//! singleton rule and its title belong to `fugue-app`; the view only says which pane is active (`SettingsEvent`).
//!
//! - The view observes `fugue-store`'s `PreferencesStore` and `WorkspaceConfigStore`, reads their state in `render`
//!   and calls them from click handlers. Opening it reads both (the host has no topic for them); the stores read
//!   again after a write and after a reconnect.
//! - What decides a control (Confirm only for a change shown whole, Save off while a change waits, an appearance
//!   control that is read-only on a newer document, what a reload keeps of the editor) is a plain function in
//!   `rules`, with unit tests.
//! - Everything from the host is untrusted data: the stores bound and escape it, the view draws it as text and
//!   never prints a configuration or a policy value to a log.
//! - Background mode is a port (`BackgroundMode`): the app implements it with `fugue-native`, so no module
//!   depends on the native layer.
//!
//! Purpose: draw and drive the settings panes over the stores; keep the last pane for the process.
//! Owner: the settings module (FUG-428).
//! Callers: `fugue-app`.

mod editor;
mod effective;
mod general;
mod host;
mod pane;
mod policy;
mod rules;
mod view;
mod workspaces;

pub use host::{BackgroundFailed, BackgroundMode, HostInfo};
pub use pane::{remember, remembered, Pane, PaneMemory};
pub use view::{SettingsEvent, SettingsView};
