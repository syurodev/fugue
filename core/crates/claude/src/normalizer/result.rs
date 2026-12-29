//! result (turn end and usage) and rate_limit_event (quota windows).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_transcript::{Content, Metadata, QuotaContent, QuotaMetadata, Redactor, UsageContent, UsageMetadata};
use fugue_vendor_contract::{sanitize_label, FailureClass, Observation, RateLimit, TurnEnd, UsageData, Window};

use super::{Frame, Normalizer};
use crate::limits::{safe_id, MAX_ID_BYTES};
use crate::redact::cut;
use crate::wire::{Obj, Read};

struct ResultFrame {
    subtype: String,
    is_error: bool,
    usage: UsageData,
    credential_expires_at: String,
    api_error_status: Option<i64>,
    /// It reports a success with no model turn and no text.
    empty: bool,
}

fn read_result(body: &Obj<'_>) -> Read<ResultFrame> {
    // Both are read whatever the other holds: a frame is checked field by field, as Go decodes it.
    let (said, turns) = (body.str("result")?, body.int("num_turns")?);
    let empty = said.is_empty() && turns == 0 && body.str("subtype")? == "success" && !body.bool("is_error")?;
    let usage = body.obj("usage")?;
    let cache = usage.int("cache_creation_input_tokens")?.saturating_add(usage.int("cache_read_input_tokens")?);
    Ok(ResultFrame {
        subtype: body.str("subtype")?,
        is_error: body.bool("is_error")?,
        usage: UsageData {
            input_tokens: usage.int("input_tokens")?,
            output_tokens: usage.int("output_tokens")?,
            cache_tokens: cache,
            thought_tokens: 0,
            cost: body.float("total_cost_usd")?,
        },
        credential_expires_at: body.str("credential_expires_at")?,
        api_error_status: body.opt_int("api_error_status")?,
        empty,
    })
}

/// Seconds since 1970 as an instant; `None` when the host clock cannot hold it.
fn unix(seconds: i64) -> Option<SystemTime> {
    let span = Duration::from_secs(seconds.unsigned_abs());
    if seconds < 0 {
        UNIX_EPOCH.checked_sub(span)
    } else {
        UNIX_EPOCH.checked_add(span)
    }
}

fn read_window(name: &str, window: &Obj<'_>) -> Read<Window> {
    Ok(Window {
        name: name.to_owned(),
        utilization: window.float("utilization")?,
        resets_at: unix(window.int("resetsAt")?),
        status: window.str("status")?,
        ..Window::default()
    })
}

fn read_limit(redactor: &dyn Redactor, body: &Obj<'_>) -> Read<Vec<Window>> {
    let info = body.obj("rate_limit_info")?;
    let (status, resets_at, kind) = (info.str("status")?, info.int("resetsAt")?, info.str("rateLimitType")?);
    let unified = info.obj("unifiedWindows")?;
    let mut windows = Vec::new();
    for name in ["five_hour", "seven_day"] {
        if unified.get(name).is_some() {
            windows.push(read_window(name, &unified.obj(name)?)?);
        }
    }
    if windows.is_empty() {
        // Masked first: the label form would hide a secret from the mask.
        let name = if safe_id(&kind) { kind } else { sanitize_label(&redactor.redact(&kind)) };
        windows.push(Window { name, resets_at: unix(resets_at), status, ..Window::default() });
    }
    for window in &mut windows {
        window.status = cut(redactor, &window.status, MAX_ID_BYTES);
    }
    Ok(windows)
}

impl Normalizer {
    /// A result, which also closes the compaction row its turn left open, before that is forgotten.
    pub(super) fn turn_result(&mut self, frame: &Frame<'_>) -> Observation {
        // With no turn the result is of a background task, and the vendor may be compacting on its own.
        let closed = if self.current_turn().is_empty() { self.unbounded_compaction() } else { self.abandoned_compaction() };
        let mut observation = self.result(frame);
        observation.updates.extend(closed);
        observation
    }

    fn result(&mut self, frame: &Frame<'_>) -> Observation {
        self.streams.end_turn();
        self.subagents.clear_events();
        let turn = self.current_turn();
        let parsed = match read_result(&frame.body) {
            Ok(parsed) if !turn.is_empty() => parsed,
            // The CLI's report that a background task ended, after the turn it ended in: nothing to show.
            Ok(parsed) if parsed.empty => return Observation::default(),
            _ => return self.unsupported(&frame.env, "result"),
        };
        let usage = parsed.usage;
        let metadata = UsageMetadata {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_tokens: usage.cache_tokens,
            cost: usage.cost,
        };
        let raw_ref = self.raw_ref(&frame.env);
        let asked = self.aborted_for_send(&turn, &parsed.subtype);
        let goes_on = self.goes_on(&turn, asked);
        let stopped = self.stopped_own(&turn) && parsed.subtype == "error_during_execution";
        // Usage items are summed per turn: the turn that goes on has one more.
        let id = if goes_on { format!("{turn}-usage-{raw_ref}") } else { format!("{turn}-usage") };
        let item = self.item(id, turn.clone(), raw_ref, Metadata::Usage(metadata), Content::Usage(UsageContent {}));
        // A hook that never answered still ran; it goes ahead of the usage item.
        let mut records = self.abandoned_hooks();
        records.push(item);
        if goes_on {
            self.reset_activity();
            return Observation { records, ..Observation::default() };
        }
        let mut end = TurnEnd {
            turn_id: turn.clone(),
            outcome: "completed".to_owned(),
            usage,
            credential_expires_at: fugue_transcript::parse_row_time(&parsed.credential_expires_at),
            ..TurnEnd::default()
        };
        if asked || stopped {
            end.outcome = "interrupted".to_owned();
        } else if parsed.subtype != "success" || parsed.is_error {
            end.outcome = "failed".to_owned();
            end.failure_code = cut(self.redactor.as_ref(), &parsed.subtype, MAX_ID_BYTES);
            end.failure = self.failure_class(parsed.api_error_status);
        }
        self.close_turn(&turn);
        Observation { records, turn_end: Some(end), ..Observation::default() }
    }

    /// The end of a turn that went on for messages the CLI then never took.
    pub(super) fn end_without_messages(&mut self, turn: &str) -> TurnEnd {
        self.close_turn(turn);
        TurnEnd { turn_id: turn.to_owned(), outcome: "interrupted".to_owned(), ..TurnEnd::default() }
    }

    fn close_turn(&mut self, turn: &str) {
        self.release_turn();
        self.reset_activity();
        self.messages_over();
        self.finalize_turn(turn);
    }

    /// 401 is a sign-in problem; 429 is the plan running out only after a rejected window.
    fn failure_class(&self, status: Option<i64>) -> FailureClass {
        match status {
            Some(401) => FailureClass::Auth,
            Some(429) if self.plan_exhausted => FailureClass::Quota,
            Some(429) => FailureClass::RateLimited,
            _ => FailureClass::None,
        }
    }

    fn finalize_turn(&mut self, turn: &str) {
        turn.clone_into(&mut self.last_turn);
        // A compaction is of its own turn: nothing later revises it.
        self.compacted = None;
        self.summary_due = false;
        self.held.turn_ended();
        if !self.vendor_turn.is_empty() {
            self.vendor_turn.clear();
            return;
        }
        if self.steer_turns.values().any(|t| t == turn) && self.turn_finished.len() < crate::limits::MAX_PENDING_INPUTS {
            self.turn_finished.insert(turn.to_owned());
        }
        self.turn.clear();
    }

    pub(super) fn rate_limit(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(windows) = read_limit(self.redactor.as_ref(), &frame.body) else { return self.unsupported(&frame.env, "rate_limit_event") };
        let raw_ref = self.raw_ref(&frame.env);
        self.plan_exhausted = windows.iter().any(|w| w.status == "rejected");
        let records = windows
            .iter()
            .map(|window| {
                let metadata = QuotaMetadata {
                    window: window.name.clone(),
                    used: window.utilization,
                    resets_at: window.resets_at,
                    ..QuotaMetadata::default()
                };
                let id = format!("quota-{raw_ref}-{}", window.name);
                let turn = self.current_turn();
                self.item(id, turn, raw_ref.clone(), Metadata::Quota(metadata), Content::Quota(QuotaContent {}))
            })
            .collect();
        Observation { records, quota: Some(RateLimit { windows, complete: false }), ..Observation::default() }
    }
}
