//! The session lifecycle as a pure state machine. Vendor text never enters it.

use fugue_platform::errcode::{Code, Error};

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $wire:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(missing_docs)]
        pub enum $name { $($variant,)+ }

        impl $name {
            /// Every value.
            pub const ALL: &[Self] = &[$(Self::$variant,)+];

            /// The wire value.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $wire,)+ }
            }

            /// The value of a wire word.
            pub fn parse(wire: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == wire)
            }
        }
    };
}

words!(
    /// A state of the session lifecycle.
    SessionState {
        Starting => "starting",
        Ready => "ready",
        Running => "running",
        AwaitingApproval => "awaiting_approval",
        Waiting => "waiting",
        Detached => "detached",
        Closed => "closed",
    }
);

words!(
    /// Why a session cannot accept work.
    WaitingReason {
        VaultLocked => "vault_locked",
        Quota => "quota",
        Capacity => "capacity",
    }
);

words!(
    /// How one turn ended.
    Outcome {
        Completed => "completed",
        Interrupted => "interrupted",
        Failed => "failed",
        Unknown => "unknown",
    }
);

words!(
    /// An input to the state machine.
    FactKind {
        Ready => "ready",
        FugueSend => "fugue_send",
        VendorTurn => "vendor_turn",
        ApprovalRequested => "approval_requested",
        ApprovalGranted => "approval_granted",
        ApprovalDenied => "approval_denied",
        TurnCompleted => "turn_completed",
        TurnInterrupted => "turn_interrupted",
        TurnFailed => "turn_failed",
        TurnUnknown => "turn_unknown",
        Wait => "wait",
        Unlocked => "unlocked",
        ProcessExited => "process_exited",
        HostRestarted => "host_restarted",
        Detach => "detach",
        Resume => "resume",
        Close => "close",
    }
);

words!(
    /// Work the session actor is asked to do.
    EffectKind {
        StartTurn => "start_turn",
        EndTurn => "end_turn",
        InterruptTurn => "interrupt_turn",
        Wait => "wait",
        Detach => "detach",
        Resume => "resume",
        Close => "close",
    }
);

/// The state; `reason` is set only while waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct State {
    pub kind: SessionState,
    pub reason: Option<WaitingReason>,
}

/// One control fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Fact<'a> {
    pub kind: FactKind,
    pub reason: Option<WaitingReason>,
    pub code: &'a str,
}

/// One piece of work.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Effect {
    pub kind: EffectKind,
    pub outcome: Option<Outcome>,
    pub code: String,
    pub reason: Option<WaitingReason>,
}

fn effect(kind: EffectKind) -> Effect {
    Effect { kind, outcome: None, code: String::new(), reason: None }
}

fn ended(outcome: Outcome, code: &str) -> Effect {
    Effect { outcome: Some(outcome), code: code.to_owned(), ..effect(EffectKind::EndTurn) }
}

fn invalid() -> Error {
    Error::new(Code::FailedPrecondition, "invalid vendor session transition")
}

fn plain(kind: SessionState) -> State {
    State { kind, reason: None }
}

fn turn_active(kind: SessionState) -> bool {
    matches!(kind, SessionState::Running | SessionState::AwaitingApproval)
}

fn valid(state: State, fact: Fact<'_>) -> bool {
    let state_ok = (state.kind == SessionState::Waiting) == state.reason.is_some();
    let fact_ok = match fact.kind {
        FactKind::TurnFailed => fact.reason.is_none() && !fact.code.is_empty(),
        FactKind::TurnUnknown => fact.code.is_empty() && matches!(fact.reason, None | Some(WaitingReason::VaultLocked)),
        FactKind::Wait => fact.code.is_empty() && fact.reason.is_some(),
        _ => fact.reason.is_none() && fact.code.is_empty(),
    };
    state_ok && fact_ok
}

/// Applies one fact. A fact the state does not take is an error.
pub fn transition(current: State, fact: Fact<'_>) -> Result<(State, Vec<Effect>), Error> {
    use FactKind as F;
    use SessionState as S;
    if !valid(current, fact) {
        return Err(invalid());
    }
    let now = current.kind;
    let from = |allowed: SessionState, next: SessionState, effects: Vec<Effect>| {
        if now == allowed {
            Ok((plain(next), effects))
        } else {
            Err(invalid())
        }
    };
    let live = !matches!(now, S::Closed | S::Detached);
    match fact.kind {
        F::Ready => from(S::Starting, S::Ready, Vec::new()),
        F::FugueSend => from(S::Ready, S::Running, vec![effect(EffectKind::StartTurn)]),
        // Vendor-origin turns are transcript data, not session commands.
        F::VendorTurn if matches!(now, S::Ready | S::Running | S::AwaitingApproval) => Ok((current, Vec::new())),
        F::ApprovalRequested => from(S::Running, S::AwaitingApproval, Vec::new()),
        F::ApprovalGranted | F::ApprovalDenied => from(S::AwaitingApproval, S::Running, Vec::new()),
        F::TurnCompleted | F::TurnInterrupted | F::TurnFailed if turn_active(now) => {
            let outcome = match fact.kind {
                F::TurnCompleted => Outcome::Completed,
                F::TurnInterrupted => Outcome::Interrupted,
                _ => Outcome::Failed,
            };
            Ok((plain(S::Ready), vec![ended(outcome, fact.code)]))
        }
        F::TurnUnknown if turn_active(now) => {
            let next = match fact.reason {
                Some(reason) => State { kind: S::Waiting, reason: Some(reason) },
                None => plain(S::Detached),
            };
            Ok((next, vec![ended(Outcome::Unknown, "")]))
        }
        F::Wait if live => {
            let mut effects = Vec::new();
            if turn_active(now) {
                effects.push(effect(EffectKind::InterruptTurn));
            }
            effects.push(Effect { reason: fact.reason, ..effect(EffectKind::Wait) });
            Ok((State { kind: S::Waiting, reason: fact.reason }, effects))
        }
        F::Unlocked if current.reason == Some(WaitingReason::VaultLocked) => Ok((plain(S::Ready), Vec::new())),
        F::ProcessExited | F::HostRestarted if live => {
            let mut effects: Vec<Effect> = turn_active(now).then(|| ended(Outcome::Unknown, "")).into_iter().collect();
            if fact.kind == F::ProcessExited {
                effects.push(effect(EffectKind::Close));
                Ok((plain(S::Closed), effects))
            } else {
                Ok((plain(S::Detached), effects))
            }
        }
        F::Detach => from(S::Ready, S::Detached, vec![effect(EffectKind::Detach)]),
        // A closed session is not final: its vendor conversation can continue.
        F::Resume if !live => Ok((plain(S::Starting), vec![effect(EffectKind::Resume)])),
        F::Close if now != S::Closed => Ok((plain(S::Closed), vec![effect(EffectKind::Close)])),
        _ => Err(invalid()),
    }
}
