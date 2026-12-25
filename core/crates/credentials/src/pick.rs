//! The choice of the account the next attempt runs as, the port of `pick.go`. Pure. A window's
//! usage only grows until it resets, so an old reading over the threshold is still true, and an
//! old one under it proves nothing.
//!
//! Failover happens among the API keys of one provider. A ChatGPT plan neither fails over nor
//! receives a session. A signed-out account is never a target; as the current account it makes
//! the session move at once, and a sign-out alone is never `all_limited`.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::account::{Account, Kind, LimitWindow};

/// The usage at which an account is left when the policy sets none.
pub const DEFAULT_THRESHOLD_PERCENT: i64 = 90;
/// How long a session stays on the account it just moved to.
const FLIP_HOLD: Duration = Duration::from_secs(5 * 60);
/// How far under the threshold an account must be before a session goes back to it.
const RETURN_GAP: f64 = 10.0;
/// Starts the label of a window that belongs to one model.
const MODEL_WINDOW_PREFIX: &str = "Weekly · ";

/// Ranks the accounts a session may move to; it never decides whether to move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Strategy {
    /// The first fine account in the person's order.
    #[default]
    Order,
    /// The one whose fullest window is the emptiest.
    Best,
    /// The one whose weekly window resets soonest.
    ConsumeFirst,
}

/// When and how a session leaves an account.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Off keeps every session where it is.
    pub enabled: bool,
    /// Zero or less means [`DEFAULT_THRESHOLD_PERCENT`].
    pub threshold_percent: i64,
    /// Replaces the threshold for weekly windows; 0 = same.
    pub weekly_threshold_percent: i64,
    /// The person's preference.
    pub order: Vec<String>,
    /// How the fine accounts are ranked.
    pub strategy: Strategy,
    /// Replaces the threshold for one account, by id.
    pub account_thresholds: HashMap<String, i64>,
}

/// Everything the choice is made from.
#[derive(Debug, Clone)]
pub struct PickInput {
    /// The rules.
    pub policy: Policy,
    /// Only the failover pool of the current account's provider is considered.
    pub accounts: Vec<Account>,
    /// The account the session is bound to.
    pub current: String,
    /// The time of the choice.
    pub now: SystemTime,
    /// When the session last switched.
    pub switched_at: Option<SystemTime>,
    /// The account left at that switch; empty for none.
    pub previous: String,
    /// The session's model; empty when unknown.
    pub model: String,
}

/// Which account the next attempt runs as. Decide on `switch` and `all_limited`, never on
/// `target != current`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickDecision {
    /// The account the next attempt runs as.
    pub target: String,
    /// Whether that is another account.
    pub switch: bool,
    /// Why the current account was left, or why nothing could be chosen.
    pub reason: String,
    /// Every signed-in account is marked exhausted.
    pub all_limited: bool,
    /// When the first of them comes back.
    pub retry_at: Option<SystemTime>,
}

fn after(mark: Option<SystemTime>, now: SystemTime) -> bool {
    mark.is_some_and(|mark| mark > now)
}

fn unix_seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The choice for `input`.
pub fn pick_account(input: &PickInput) -> PickDecision {
    let stay = PickDecision { target: input.current.clone(), ..PickDecision::default() };
    let mut ordered = failover_pool(input);
    if !input.policy.enabled || ordered.len() < 2 {
        return stay;
    }
    // Stable: accounts the order does not name keep the input order, after those it names. A
    // name that is twice in the order ranks by its last place.
    ordered.sort_by_key(|a| input.policy.order.iter().rposition(|id| *id == a.id).unwrap_or(usize::MAX));
    let Some(current) = ordered.iter().find(|a| a.id == input.current) else {
        return stay;
    };
    let why = if current.signed_in { over_limit(current, input, 0.0) } else { Some("signed out".to_owned()) };
    let Some(why) = why else { return stay };
    // A refusal or a sign-out is not a number that may drop again, so it is never held.
    let refused = after(current.exhausted_until, input.now) || !current.signed_in;
    let held = input.switched_at.is_some_and(|at| input.now.duration_since(at).map_or(true, |since| since < FLIP_HOLD));
    if !refused && held {
        return stay;
    }
    leave(input, &ordered, current, why)
}

fn leave(input: &PickInput, ordered: &[&Account], current: &Account, why: String) -> PickDecision {
    let (mut fine, mut skipped) = (Vec::new(), Vec::new());
    for &a in ordered.iter().filter(|a| a.id != current.id) {
        if !a.signed_in {
            skipped.push(if a.label.is_empty() { a.id.as_str() } else { a.label.as_str() });
            continue;
        }
        // A cooldown keeps a candidate out, not the account the session already runs on.
        if after(a.cooldown_until, input.now) {
            continue;
        }
        let margin = if a.id == input.previous { RETURN_GAP } else { 0.0 };
        if over_limit(a, input, margin).is_none() {
            fine.push(a);
        }
    }
    if let Some(best) = best_target(&fine, input) {
        let mut reason = why;
        if !skipped.is_empty() {
            reason = format!("{reason}; skipped {} (signed out)", skipped.join(", "));
        }
        return PickDecision { target: best.id.clone(), switch: true, reason, ..PickDecision::default() };
    }
    let stay = PickDecision { target: current.id.clone(), reason: why, ..PickDecision::default() };
    if current.signed_in {
        if let Some(retry_at) = earliest_return(ordered, input.now) {
            return PickDecision { all_limited: true, retry_at: Some(retry_at), ..stay };
        }
    }
    stay
}

fn failover_pool(input: &PickInput) -> Vec<&Account> {
    let mut provider = None;
    for a in input.accounts.iter().filter(|a| a.id == input.current) {
        if a.kind != Kind::ApiKey {
            return Vec::new();
        }
        provider = Some(a.provider);
    }
    input.accounts.iter().filter(|a| Some(a.provider) == provider && a.kind == Kind::ApiKey).collect()
}

/// Why the account may not run an attempt, or `None` when it may.
fn over_limit(a: &Account, input: &PickInput, margin: f64) -> Option<String> {
    if after(a.exhausted_until, input.now) {
        return Some("usage limit reached".to_owned());
    }
    let policy = &input.policy;
    let mut threshold = policy.account_thresholds.get(&a.id).copied().filter(|own| *own > 0).unwrap_or(policy.threshold_percent);
    if threshold <= 0 {
        threshold = DEFAULT_THRESHOLD_PERCENT;
    }
    live_windows(a, input).find_map(|w| {
        let weekly = policy.weekly_threshold_percent > 0 && is_weekly(&w.label);
        let limit = if weekly { policy.weekly_threshold_percent } else { threshold } as f64;
        (w.used_percent >= limit - margin).then(|| format!("{} {:.0}% ≥ {limit:.0}%", w.label, w.used_percent))
    })
}

/// The readings that have not reset and count for the model.
fn live_windows<'a>(a: &'a Account, input: &'a PickInput) -> impl Iterator<Item = &'a LimitWindow> {
    let now = unix_seconds(input.now);
    a.usage.iter().filter(move |w| (w.resets_at == 0 || w.resets_at > now) && applies_to(&w.label, &input.model))
}

fn best_target<'a>(fine: &[&'a Account], input: &PickInput) -> Option<&'a Account> {
    // The lowest key, then those without one; a tie keeps the order.
    let key = |a: &Account| match input.policy.strategy {
        Strategy::Order => None,
        Strategy::Best => live_windows(a, input).map(|w| w.used_percent).reduce(f64::max),
        Strategy::ConsumeFirst => {
            live_windows(a, input).filter(|w| w.resets_at > 0 && is_weekly(&w.label)).map(|w| w.resets_at).min().map(|at| at as f64)
        }
    };
    fine.iter().copied().min_by(|a, b| match (key(a), key(b)) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        (a, b) => b.is_some().cmp(&a.is_some()),
    })
}

/// When the first signed-in account comes back, if every one of them is marked exhausted.
fn earliest_return(accounts: &[&Account], now: SystemTime) -> Option<SystemTime> {
    let mut first: Option<SystemTime> = None;
    for a in accounts.iter().filter(|a| a.signed_in) {
        let back = a.exhausted_until.filter(|back| *back > now)?;
        first = Some(first.map_or(back, |held| held.min(back)));
    }
    first
}

fn is_weekly(label: &str) -> bool {
    let label = label.to_lowercase();
    label.contains("week") || label.starts_with("7-day")
}

/// A window of one model counts only when the model's id or alias contains its name, ignoring
/// case and what is not a letter or a digit.
fn applies_to(label: &str, model: &str) -> bool {
    let Some(name) = label.strip_prefix(MODEL_WINDOW_PREFIX) else {
        return true;
    };
    let plain = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (name, model) = (plain(name), plain(model));
    !name.is_empty() && !model.is_empty() && model.contains(&name)
}
