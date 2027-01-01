//! What a request is answered with.

use std::time::Duration;

use fugue_platform::errcode::Error;

/// The outcome of a request that was not refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A window got it. Not that the user has seen or accepted it.
    Delivered,
    NoWindow,
    NotSupported,
    /// The user declined a draft for this screen and target a short while ago.
    Declined,
}

impl Status {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::NoWindow => "no_window",
            Self::NotSupported => "not_supported",
            Self::Declined => "declined",
        }
    }
}

/// The stable code of a refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    UnknownModule,
    UnknownScreen,
    UnknownView,
    /// A target without exactly the keys of the screen, or with a value that does not show.
    InvalidTarget,
    /// No such item, or none this workspace sees.
    TargetNotVisible,
    UnknownField,
    UserOnlyField,
    SecretField,
    InvalidValue,
    TooLarge,
    RateLimited,
    VaultLocked,
    /// No result of this id for this session and screen: never kept, dropped, or another's.
    UnknownResult,
    UnknownAction,
    /// An action of the session already waits for the user.
    AlreadyWaiting,
    /// The action would change something, and the session is in Plan mode.
    PlanMode,
    /// The user declined a draft for this screen and target a short while ago.
    DeclinedRecently,
}

impl Code {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnknownModule => "unknown_module",
            Self::UnknownScreen => "unknown_screen",
            Self::UnknownView => "unknown_view",
            Self::InvalidTarget => "invalid_target",
            Self::TargetNotVisible => "target_not_visible",
            Self::UnknownField => "unknown_field",
            Self::UserOnlyField => "user_only_field",
            Self::SecretField => "secret_field",
            Self::InvalidValue => "invalid_value",
            Self::TooLarge => "too_large",
            Self::RateLimited => "rate_limited",
            Self::VaultLocked => "vault_locked",
            Self::UnknownResult => "unknown_result",
            Self::UnknownAction => "unknown_action",
            Self::AlreadyWaiting => "already_waiting",
            Self::PlanMode => "plan_mode",
            Self::DeclinedRecently => "declined_recently",
        }
    }
}

/// Why a request was not delivered. It never repeats a value.
#[derive(Debug)]
pub enum Refusal {
    Rule {
        code: Code,
        /// A registered field, `list.attribute`, or empty.
        field: String,
        /// Set with [`Code::RateLimited`].
        retry_after: Duration,
    },
    Failed(Error),
}

pub(crate) fn refused(code: Code) -> Refusal {
    Refusal::Rule { code, field: String::new(), retry_after: Duration::ZERO }
}

pub(crate) fn refused_field(code: Code, field: &str) -> Refusal {
    Refusal::Rule { code, field: field.to_string(), retry_after: Duration::ZERO }
}
