//! The choices a connection holds (FUG-528), each with its number on the wire.
//!
//! What to keep: a value this app does not know is `Unknown`, never the nearest known one, and `Unknown` goes
//! back as a number the host refuses. It is not 0, which for the SSL mode means "the host decides".

use super::pb::database as pb;

/// A number no enum of the proto has.
const UNKNOWN_ON_THE_WIRE: i32 = -1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbEngine {
    Postgres,
    /// MariaDB too.
    MySql,
    #[default]
    Unknown,
}

impl DbEngine {
    pub(crate) fn from_wire(value: i32) -> Self {
        match pb::DbEngine::try_from(value) {
            Ok(pb::DbEngine::Postgres) => Self::Postgres,
            Ok(pb::DbEngine::Mysql) => Self::MySql,
            _ => Self::Unknown,
        }
    }

    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::Postgres => pb::DbEngine::Postgres as i32,
            Self::MySql => pb::DbEngine::Mysql as i32,
            Self::Unknown => UNKNOWN_ON_THE_WIRE,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbAuth {
    UserPassword,
    NoAuth,
    #[default]
    Unknown,
}

impl DbAuth {
    pub(crate) fn from_wire(value: i32) -> Self {
        match pb::DbAuth::try_from(value) {
            Ok(pb::DbAuth::UserPassword) => Self::UserPassword,
            Ok(pb::DbAuth::None) => Self::NoAuth,
            _ => Self::Unknown,
        }
    }

    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::UserPassword => pb::DbAuth::UserPassword as i32,
            Self::NoAuth => pb::DbAuth::None as i32,
            Self::Unknown => UNKNOWN_ON_THE_WIRE,
        }
    }
}

/// Where a password is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbSaveMode {
    Forever,
    UntilRestart,
    Never,
    #[default]
    Unknown,
}

impl DbSaveMode {
    pub(crate) fn from_wire(value: i32) -> Self {
        match pb::DbSaveMode::try_from(value) {
            Ok(pb::DbSaveMode::Forever) => Self::Forever,
            Ok(pb::DbSaveMode::UntilRestart) => Self::UntilRestart,
            Ok(pb::DbSaveMode::Never) => Self::Never,
            _ => Self::Unknown,
        }
    }

    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::Forever => pb::DbSaveMode::Forever as i32,
            Self::UntilRestart => pb::DbSaveMode::UntilRestart as i32,
            Self::Never => pb::DbSaveMode::Never as i32,
            Self::Unknown => UNKNOWN_ON_THE_WIRE,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbSslMode {
    /// The host decides: `require`, or `disable` for a loopback host.
    #[default]
    Default,
    Disable,
    Require,
    VerifyCa,
    VerifyFull,
    Unknown,
}

impl DbSslMode {
    pub(crate) fn from_wire(value: i32) -> Self {
        match pb::DbSslMode::try_from(value) {
            Ok(pb::DbSslMode::Unspecified) => Self::Default,
            Ok(pb::DbSslMode::Disable) => Self::Disable,
            Ok(pb::DbSslMode::Require) => Self::Require,
            Ok(pb::DbSslMode::VerifyCa) => Self::VerifyCa,
            Ok(pb::DbSslMode::VerifyFull) => Self::VerifyFull,
            Err(_) => Self::Unknown,
        }
    }

    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::Default => pb::DbSslMode::Unspecified as i32,
            Self::Disable => pb::DbSslMode::Disable as i32,
            Self::Require => pb::DbSslMode::Require as i32,
            Self::VerifyCa => pb::DbSslMode::VerifyCa as i32,
            Self::VerifyFull => pb::DbSslMode::VerifyFull as i32,
            Self::Unknown => UNKNOWN_ON_THE_WIRE,
        }
    }
}

/// Whether a connection belongs to every workspace or to one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbScope {
    Global,
    Workspace,
    #[default]
    Unknown,
}

impl DbScope {
    pub(crate) fn from_wire(value: i32) -> Self {
        match pb::DbScopeKind::try_from(value) {
            Ok(pb::DbScopeKind::Global) => Self::Global,
            Ok(pb::DbScopeKind::Workspace) => Self::Workspace,
            _ => Self::Unknown,
        }
    }

    pub(crate) fn wire(self) -> i32 {
        match self {
            Self::Global => pb::DbScopeKind::Global as i32,
            Self::Workspace => pb::DbScopeKind::Workspace as i32,
            Self::Unknown => UNKNOWN_ON_THE_WIRE,
        }
    }
}
