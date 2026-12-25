//! The 220 vectors of the Go host's `pick_test.go`, and its cases that the vectors do not cover.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::{pick_account, Account, Kind, LimitWindow, PickDecision, PickInput, Policy, Provider, Strategy};

const VECTORS: &str = include_str!("../../../../../internal/credentials/testdata/pick-vectors.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    label: String,
    used: f64,
    #[serde(default)]
    resets_in: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    id: String,
    signed_in: bool,
    #[serde(default)]
    exhausted_in: i64,
    #[serde(default)]
    cooldown_in: i64,
    #[serde(default)]
    usage: Option<Vec<Window>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rules {
    enabled: bool,
    #[serde(default)]
    threshold: i64,
    #[serde(default)]
    weekly_threshold: i64,
    #[serde(default)]
    order: Option<Vec<String>>,
    #[serde(default)]
    strategy: String,
    #[serde(default)]
    account_thresholds: Option<HashMap<String, i64>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Want {
    #[serde(default)]
    target: String,
    #[serde(default)]
    switch: bool,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    all_limited: bool,
    #[serde(default)]
    retry_in: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    policy: Rules,
    accounts: Vec<Held>,
    current: String,
    #[serde(default)]
    switched_ago: i64,
    #[serde(default)]
    previous: String,
    #[serde(default)]
    model: String,
    want: Want,
}

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_793_620_800)
}

fn offset(seconds: i64) -> Option<SystemTime> {
    let by = Duration::from_secs(seconds.unsigned_abs());
    (seconds != 0).then(|| if seconds > 0 { now() + by } else { now() - by })
}

fn account(held: Held) -> Account {
    let usage = held.usage.unwrap_or_default().into_iter().map(|w| LimitWindow {
        label: w.label,
        used_percent: w.used,
        resets_at: if w.resets_in == 0 { 0 } else { 1_793_620_800 + w.resets_in },
    });
    Account {
        label: format!("L{}", held.id),
        id: held.id,
        provider: Provider::Anthropic,
        kind: Kind::ApiKey,
        signed_in: held.signed_in,
        exhausted_until: offset(held.exhausted_in),
        cooldown_until: offset(held.cooldown_in),
        usage: usage.collect(),
        observed_at: None,
        created_at: None,
    }
}

#[test]
fn every_go_vector_gives_the_same_decision() {
    let cases: Vec<Case> = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(cases.len(), 220);
    for (index, case) in cases.into_iter().enumerate() {
        let rules = case.policy;
        let input = PickInput {
            policy: Policy {
                enabled: rules.enabled,
                threshold_percent: rules.threshold,
                weekly_threshold_percent: rules.weekly_threshold,
                order: rules.order.unwrap_or_default(),
                strategy: match rules.strategy.as_str() {
                    "best" => Strategy::Best,
                    "consumeFirst" => Strategy::ConsumeFirst,
                    _ => Strategy::Order,
                },
                account_thresholds: rules.account_thresholds.unwrap_or_default(),
            },
            accounts: case.accounts.into_iter().map(account).collect(),
            current: case.current,
            now: now(),
            switched_at: offset(-case.switched_ago),
            previous: case.previous,
            model: case.model,
        };
        let want = PickDecision {
            target: case.want.target,
            switch: case.want.switch,
            reason: case.want.reason,
            all_limited: case.want.all_limited,
            retry_at: offset(case.want.retry_in),
        };
        assert_eq!(pick_account(&input), want, "vector {index}");
    }
}

fn key(id: &str, provider: Provider, kind: Kind, exhausted: i64) -> Account {
    let held = Held { id: id.to_owned(), signed_in: true, exhausted_in: exhausted, cooldown_in: 0, usage: None };
    Account { provider, kind, ..account(held) }
}

fn pick(current: &str, accounts: Vec<Account>) -> PickDecision {
    pick_account(&PickInput {
        policy: Policy { enabled: true, ..Policy::default() },
        accounts,
        current: current.to_owned(),
        now: now(),
        switched_at: None,
        previous: String::new(),
        model: String::new(),
    })
}

#[test]
fn a_chatgpt_plan_neither_fails_over_nor_receives_a_session() {
    let plan = |exhausted| key("plan", Provider::OpenAi, Kind::ChatGpt, exhausted);
    let api = |id, exhausted| key(id, Provider::OpenAi, Kind::ApiKey, exhausted);
    assert!(!pick("plan", vec![plan(3600), api("a", 0), api("b", 0)]).switch);
    let only = pick("a", vec![api("a", 3600), plan(0)]);
    assert!(!only.switch && !only.all_limited);
}

#[test]
fn failover_stays_within_one_provider() {
    let first = key("a", Provider::Anthropic, Kind::ApiKey, 3600);
    let other = key("o", Provider::OpenAi, Kind::ApiKey, 0);
    assert!(!pick("a", vec![first.clone(), other.clone()]).switch);
    let sibling = key("s", Provider::Anthropic, Kind::ApiKey, 0);
    assert_eq!(pick("a", vec![first, other, sibling]).target, "s");
}
