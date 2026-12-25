//! The persistence boundary of the vault.

use fugue_platform::errcode::Error;

/// Persists the one vault keyring, as the JSON it is stored as: the wrapped data key and the KDF
/// parameters, never the data key or the Master Password. The vault parses the bytes, so a store
/// only moves them.
///
/// The calls may block: the vault makes them off the async runtime, except the one in
/// [`crate::Vault::new`].
pub trait KeyringStore: Send + Sync {
    /// The stored keyring, or `None` when the store confirms there is none. Anything it cannot
    /// confirm is an error: the vault then stays locked.
    fn load(&self) -> Result<Option<Vec<u8>>, Error>;

    /// Stores the first keyring. It must never replace one that exists: that would lose every
    /// record sealed under it. An existing keyring is `already_exists`.
    fn create(&self, keyring: &[u8]) -> Result<(), Error>;
}
