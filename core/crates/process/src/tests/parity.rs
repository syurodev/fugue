//! The vectors `internal/process` writes (`TestParityVectorsForTheRustPortAreCurrent`): every
//! expected value is what the Go package does.

use std::ffi::OsString;
use std::path::Path;

use serde::Deserialize;

use crate::cgroup::{unit_name, valid_unit};
use crate::launch::Expansion;
use crate::procstat::{cgroup_path_of_unit, events_unpopulated, linux_token, parse_procs, parse_stat, token_boot_id, user_manager_path};
use crate::{default_allowlist, filter_env, Options, Reason, StopProof, StopStatus};

#[derive(Deserialize)]
struct Stat {
    line: String,
    result: String,
    pid: i32,
    ppid: i32,
    pgid: i32,
    token: String,
}

#[derive(Deserialize)]
struct Text {
    input: String,
    output: String,
    ok: bool,
}

#[derive(Deserialize)]
struct Env {
    base: Vec<String>,
    homes: Option<std::collections::BTreeMap<String, String>>,
    extras: Option<Vec<String>>,
    result: Vec<String>,
}

#[derive(Deserialize)]
struct Proof {
    status: String,
    reason: String,
    confirmed: bool,
}

#[derive(Deserialize)]
struct Vectors {
    stat: Vec<Stat>,
    user_manager: Vec<Text>,
    scope_path: Vec<Text>,
    events: Vec<Text>,
    procs: Vec<Text>,
    unit_name: Vec<Text>,
    valid_unit: Vec<Text>,
    boot_id: Vec<Text>,
    systemd_args: Vec<String>,
    env: Vec<Env>,
    proofs: Vec<Proof>,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/parity.json")).unwrap()
}

fn check(name: &str, vectors: &[Text], port: impl Fn(&str) -> Option<String>) {
    assert!(!vectors.is_empty());
    for vector in vectors {
        let want = vector.ok.then(|| vector.output.clone());
        assert_eq!(port(&vector.input), want, "{name}: {:?}", vector.input);
    }
}

fn flag(set: bool) -> Option<String> {
    set.then(String::new)
}

#[test]
fn stat_lines_parse_as_in_go() {
    for vector in vectors().stat {
        let parsed = parse_stat(&vector.line);
        let result = match parsed {
            None => "malformed",
            Some(stat) if !stat.live => "not_live",
            Some(_) => "ok",
        };
        // Go reports a dead state before it parses the numbers, so its two refusals may name
        // the same line differently; a live entry is what matters.
        assert_eq!(result == "ok", vector.result == "ok", "{:?}", vector.line);
        if let (Some(stat), "ok") = (parsed, result) {
            assert_eq!((stat.pid, stat.ppid, stat.pgid), (vector.pid, vector.ppid, vector.pgid));
            assert_eq!(linux_token("boot", stat.start_time), vector.token);
        }
    }
}

#[test]
fn cgroup_files_and_names_parse_as_in_go() {
    let v = vectors();
    check("user manager", &v.user_manager, |input| user_manager_path(input, 1000));
    check("scope path", &v.scope_path, |input| cgroup_path_of_unit(input, "fugue-vendor-s1.scope").map(str::to_owned));
    check("events", &v.events, |input| flag(events_unpopulated(input)));
    check("procs", &v.procs, |input| parse_procs(input).map(|pids| serde_json::to_string(&pids).unwrap()));
    check("unit name", &v.unit_name, unit_name);
    check("valid unit", &v.valid_unit, |input| flag(valid_unit(input)));
    check("boot id", &v.boot_id, |input| token_boot_id(input).map(str::to_owned));
}

#[test]
fn the_launcher_arguments_are_gos() {
    let options = Options {
        argv: ["claude", "--print"].map(OsString::from).to_vec(),
        memory_max: "2G".to_owned(),
        cpu_weight: 100,
        ..Options::default()
    };
    let run = Path::new("/usr/bin/systemd-run");
    let args = crate::launch::systemd_args(run, "fugue-vendor-s1.scope", Expansion::None, Path::new("claude"), &options);
    let mut want: Vec<OsString> = vectors().systemd_args.iter().map(OsString::from).collect();
    // The one difference: Go does not collect a failed unit.
    let after = want.iter().position(|argument| argument == "--quiet").unwrap() + 1;
    want.insert(after, "--collect".into());
    assert_eq!(args, want);
}

#[test]
fn the_environment_is_gos() {
    fn pairs(entries: &[String]) -> impl Iterator<Item = (&str, &str)> {
        entries.iter().filter_map(|entry| entry.split_once('='))
    }
    for vector in vectors().env {
        let base = pairs(&vector.base).map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let homes = vector.homes.iter().flatten().map(|(k, v)| (k.as_str(), v.as_str()));
        let extras = vector.extras.iter().flatten();
        let extras = extras.filter_map(|entry| entry.split_once('='));
        let env = filter_env(base, default_allowlist(), homes, extras);
        let got: Vec<String> = env.iter().map(|(k, v)| format!("{}={}", k.to_str().unwrap(), v.to_str().unwrap())).collect();
        assert_eq!(got, vector.result);
    }
}

#[test]
fn confirmed_trees_are_gos() {
    let reasons = [
        Reason::CgroupEmpty,
        Reason::ProcessUnreadable,
        Reason::ScopeRemoved,
        Reason::BootChanged,
        Reason::ScopeUnavailable,
        Reason::ScopeUnverified,
        Reason::GroupEmpty,
        Reason::GroupNotEmpty,
        Reason::ContextCanceled,
        Reason::InterruptFailed,
        Reason::KillFailed,
        Reason::PipeHeldOpen,
        Reason::IdentityMismatch,
    ];
    let proofs = vectors().proofs;
    assert_eq!(proofs.len(), reasons.len() * 2);
    for vector in proofs {
        let reason = *reasons.iter().find(|reason| reason.as_str() == vector.reason).unwrap();
        let status = [StopStatus::Proved, StopStatus::Unknown].into_iter().find(|status| status.as_str() == vector.status).unwrap();
        // The one difference: a stop gives these two only after it saw the tree empty.
        let seen_empty = matches!(reason, Reason::InterruptFailed | Reason::ContextCanceled);
        assert_eq!(StopProof { status, reason }.tree_confirmed_gone(), vector.confirmed || seen_empty, "{}", vector.reason);
    }
    assert!(!StopProof::unknown(Reason::LeaderGone).tree_confirmed_gone());
}
