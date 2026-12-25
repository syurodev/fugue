//! What is known of one account. No field holds a secret.

use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};
use serde::{Deserialize, Serialize};

/// A model provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Provider {
    Anthropic,
    OpenAi,
}

impl Provider {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        [Self::Anthropic, Self::OpenAi].into_iter().find(|p| p.as_str() == text)
    }
}

/// How an account authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Billed per token.
    ApiKey,
    /// A ChatGPT plan; never takes part in automatic failover.
    ChatGpt,
}

impl Kind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::ChatGpt => "chatgpt",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        [Self::ApiKey, Self::ChatGpt].into_iter().find(|k| k.as_str() == text)
    }
}

/// A Claude.ai subscription is never used by the native runtime.
pub(crate) fn validate_kind(provider: Provider, kind: Kind) -> Result<(), Error> {
    match (provider, kind) {
        (Provider::Anthropic, Kind::ChatGpt) => Err(Error::new(Code::InvalidArgument, "this provider does not offer that way to sign in")),
        _ => Ok(()),
    }
}

/// One ceiling a provider puts on an account: a window that resets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    /// Names the window.
    #[serde(default)]
    pub label: String,
    /// How full it is.
    #[serde(default)]
    pub used_percent: f64,
    /// A Unix second, or 0 when the reset is unknown.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub resets_at: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// One provider account.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    /// Identifier.
    pub id: String,
    /// Provider.
    pub provider: Provider,
    /// How it authenticates.
    pub kind: Kind,
    /// The person's name for it.
    pub label: String,
    /// False once the provider refused the credential for good.
    pub signed_in: bool,
    /// When a real limit refusal says it is usable again.
    pub exhausted_until: Option<SystemTime>,
    /// Keeps it out of selection without saying it reached a limit.
    pub cooldown_until: Option<SystemTime>,
    /// The last readings.
    pub usage: Vec<LimitWindow>,
    /// When `usage` was last updated.
    pub observed_at: Option<SystemTime>,
    /// When it was added.
    pub created_at: Option<SystemTime>,
}
