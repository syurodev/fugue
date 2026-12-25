//! Purpose: the accounts of model providers in `credential_accounts`, their sealed API keys and
//! ChatGPT tokens, the merging of rate-limit readings and the choice of the next account. The
//! Rust port of `internal/credentials`, over the same rows and record bindings (FUG-626).
//! Owner: Fugue core maintainers (accounts).
//! Callers: none yet. The accounts of the model-adapter runtime are not what a Claude session
//! uses: a session follows the vendor CLI's own login (`fugue-login`).
//!
//! An [`Account`] never holds a secret. A secret is sealed by the vault before it is written and
//! opened only on request, so every call that needs one is refused while the vault is locked.

mod account;
mod book;
mod pick;
mod secret;
mod usage;

pub use account::{Account, Kind, LimitWindow, Provider};
pub use book::Book;
pub use pick::{pick_account, PickDecision, PickInput, Policy, Strategy, DEFAULT_THRESHOLD_PERCENT};
pub use secret::ChatGptTokens;

#[cfg(test)]
mod tests;
