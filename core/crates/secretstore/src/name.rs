//! The rules of secret names, scopes and owners. The messages are the Go host's.

use fugue_platform::errcode::{Code, Error};

const MAX_NAME_BYTES: usize = 64;

/// `global`, or `workspace` with the workspace's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub kind: String,
    pub id: String,
}

impl Scope {
    /// The host-wide scope.
    pub fn global() -> Self {
        Self { kind: "global".to_owned(), id: String::new() }
    }

    /// The scope of one workspace.
    pub fn workspace(id: impl Into<String>) -> Self {
        Self { kind: "workspace".to_owned(), id: id.into() }
    }
}

/// The host service a record belongs to. An owned record is never listed, journaled or reachable
/// through the public API. It is a constant of the calling service; no request field sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// An ordinary user secret.
    User,
    /// Passphrases and passwords of SSH configurations.
    Ssh,
    /// Passwords of database connections.
    Database,
    /// Passwords and tokens of ArgoCD profiles.
    ArgoCd,
}

impl Owner {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::User => "",
            Self::Ssh => "sshconn",
            Self::Database => "database",
            Self::ArgoCd => "argocd",
        }
    }

    /// The names only this owner may use.
    const fn prefix(self) -> Option<&'static str> {
        match self {
            Self::User => None,
            Self::Ssh => Some("ssh."),
            Self::Database => Some("database."),
            Self::ArgoCd => Some("argocd."),
        }
    }
}

fn invalid_name(message: &'static str) -> Error {
    Error::new(Code::SecretsInvalidName, message)
}

/// 1 to 64 ASCII characters `[A-Za-z0-9_.-]`, the first a letter or digit.
pub fn validate_name(name: &str) -> Result<(), Error> {
    let first = name.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric());
    if !first || name.len() > MAX_NAME_BYTES || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')) {
        return Err(invalid_name("secret name must be 1..64 ASCII characters [A-Za-z0-9_.-] starting with a letter or digit"));
    }
    Ok(())
}

fn has_prefix(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// [`validate_name`] and none of the reserved prefixes: every name a user or agent gives.
pub fn validate_public_name(name: &str) -> Result<(), Error> {
    validate_name(name)?;
    let reserved = [Owner::Ssh, Owner::Database, Owner::ArgoCd].into_iter().filter_map(Owner::prefix);
    if reserved.into_iter().any(|prefix| has_prefix(name, prefix)) {
        return Err(invalid_name("secret names starting with ssh., database. or argocd. are reserved for host services"));
    }
    Ok(())
}

/// A valid name in the owner's reserved space.
pub fn validate_owned_name(owner: Owner, name: &str) -> Result<(), Error> {
    let Some(prefix) = owner.prefix() else {
        return Err(Error::new(Code::InvalidArgument, "unknown secret owner"));
    };
    validate_name(name)?;
    if !has_prefix(name, prefix) {
        return Err(invalid_name("secret name is outside the owner's reserved space"));
    }
    Ok(())
}

/// A global scope has no id; a workspace scope has one.
pub fn validate_scope(scope: &Scope) -> Result<(), Error> {
    let refuse = |message: &'static str| Err(Error::new(Code::InvalidArgument, message));
    match scope.kind.as_str() {
        "global" if scope.id.is_empty() => Ok(()),
        "global" => refuse("global secret scope must not have a scope_id"),
        "workspace" if !scope.id.is_empty() => Ok(()),
        "workspace" => refuse("workspace secret scope requires a scope_id"),
        _ => refuse("secret scope_kind must be global or workspace"),
    }
}
