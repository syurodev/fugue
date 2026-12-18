//! The Vault module: the startup gate that stands in front of the app until the vault is unlocked (set up,
//! unlock, unlock with the recovery key, the recovery key shown once) and the vault slot (lock, the secret list,
//! add, replace and delete). It follows the pattern of the Accounts module (FUG-390):
//!
//! - `VaultGateView` and `VaultSlotView` are `Entity`s that observe the store's `VaultStore`, read `state()` in
//!   `render` and call the store from click handlers. They never see the hostlink or a wire type.
//! - What is pure (grouping the secret list, the timestamp) is a plain function with unit tests, in `groups`.
//! - The only colours are `Tokens` from `fugue-kit`.
//! - The host's rules stay in the host. The views only keep conveniences: the two passphrase fields must agree
//!   before anything is sent, and a button waits for the fields it needs.
//! - A passphrase or a secret value is typed into a masked Kit input, becomes a `SecretText` when sent (moved
//!   into the request by the store, overwritten when dropped) and the field is emptied at once; a failure asks
//!   for it again. The recovery key is shown in a read-only input so it can be selected, as Electron's
//!   `select-all` text, and is emptied when its panel closes.
//!
//! Purpose: draw what `fugue-store` holds for the vault and hand the user's gestures back to the store.
//! Owner: the vault module (FUG-400).
//! Callers: `fugue-app`.

mod controls;
mod fields;
mod gate;
mod gate_forms;
mod groups;
mod secret_form;
mod secret_rows;
mod slot;

pub use gate::VaultGateView;
pub use slot::VaultSlotView;
