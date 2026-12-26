//! Whether one of Fugue's tools runs, asks or is refused. The same table as
//! `internal/interaction/policy.go`; it never applies to a vendor's request.

use fugue_platform::errcode::{Code, Error};

use crate::types::Outcome;

/// The policy of an environment tag.
pub trait TagPolicy: Send + Sync {
    /// Whether every action on a target with this tag is confirmed.
    fn requires_confirmation(&self, tag: &str) -> bool;
    /// Grows with every change of the tag's policy.
    fn policy_revision(&self, tag: &str) -> u64;
}

/// The approval mode of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalMode {
    Plan,
    Ask,
    Auto,
    Full,
}

/// The highest impact an operation can cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskLevel {
    Read,
    Write,
    Destructive,
    External,
}

/// How a tool is confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Never,
    EnvTag,
    Always,
    Custom,
}

/// What a tool declares about itself.
#[derive(Clone, Copy, Debug)]
pub struct Descriptor {
    pub risk: RiskLevel,
    pub confirm: Confirm,
}

/// One call of a tool. No `Debug`: a scope key can hold what the call runs.
#[derive(Clone, Default)]
pub struct Call {
    pub grant_scope_key: String,
    pub env_tag: String,
    /// The risk and confirmation of this call, for a tool that declares [`Confirm::Custom`].
    pub effective: Option<(RiskLevel, Confirm)>,
    pub has_target: bool,
    pub critical: bool,
    /// The call needs more than the current sandbox profile allows.
    pub needs_escalation: bool,
    /// The shell rules said the command is confirmed.
    pub shell_ask: bool,
}

/// What to do with a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    /// Run, under a session grant the user gave before.
    RunGranted,
    Ask {
        offers: Vec<Outcome>,
        escalation: bool,
    },
    /// Plan mode runs nothing that changes anything.
    RefusePlanMode,
}

/// `granted` says whether a session grant covers the call's scope key.
pub fn decide(
    mode: ApprovalMode,
    descriptor: Descriptor,
    call: &Call,
    tags: Option<&dyn TagPolicy>,
    granted: impl FnOnce(&str) -> bool,
) -> Result<Verdict, Error> {
    let (risk, confirm) = match (descriptor.confirm, call.effective) {
        (Confirm::Custom, Some(effective)) => effective,
        (Confirm::Custom, None) => {
            return Err(Error::new(Code::InvalidArgument, "invalid effective risk for custom confirm"));
        }
        (confirm, _) => (descriptor.risk, confirm),
    };
    let tagged = matches!(confirm, Confirm::EnvTag | Confirm::Custom) || descriptor.confirm == Confirm::Custom;
    let hard = call.critical
        || confirm == Confirm::Always
        || (call.has_target && risk != RiskLevel::Read && tagged && tags.is_none_or(|tags| tags.requires_confirmation(&call.env_tag)));
    if hard {
        return Ok(Verdict::Ask { offers: vec![Outcome::AllowedOnce], escalation: false });
    }
    if mode == ApprovalMode::Plan && risk != RiskLevel::Read {
        return Ok(Verdict::RefusePlanMode);
    }
    let asks = call.needs_escalation
        || match mode {
            ApprovalMode::Auto => matches!(risk, RiskLevel::Destructive | RiskLevel::External) || call.shell_ask,
            ApprovalMode::Ask => risk != RiskLevel::Read,
            ApprovalMode::Plan | ApprovalMode::Full => false,
        };
    Ok(if !asks {
        Verdict::Run
    } else if !call.grant_scope_key.is_empty() && granted(&call.grant_scope_key) {
        Verdict::RunGranted
    } else {
        Verdict::Ask { offers: vec![Outcome::AllowedOnce, Outcome::AllowedSession], escalation: call.needs_escalation }
    })
}
