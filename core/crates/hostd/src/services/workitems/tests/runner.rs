//! The runner of `gh`: how long it may run, one at a time, what it is given and what of its
//! output is read. A fake `gh` only.

use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{link_branch, listed, refresh, Rig, WAIT};
use crate::services::served::until;
use crate::services::workitems::gh::{Failed, Gh, Limits};
use crate::services::workitems::pr::Reader;

fn limits(wait: Duration, hard: Duration) -> Limits {
    Limits { wait, hard, refresh: Duration::from_secs(600) }
}

fn clock() -> Arc<fugue_platform::clock::FakeClock> {
    Arc::new(fugue_platform::clock::FakeClock::new(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_793_613_600)))
}

impl Rig {
    fn finished(&self) -> bool {
        self.repo.join(".fake-gh/finished").exists()
    }

    /// The process the fake `gh` started, once it says.
    async fn child(&self) -> String {
        let at = self.repo.join(".fake-gh/child");
        let read = || fs::read_to_string(&at).unwrap_or_default();
        until("the fake gh started a child", || read().ends_with('\n')).await;
        read().trim().to_owned()
    }

    /// The runner on its own.
    fn gh(&self, limits: Limits) -> Gh {
        let env = [("PATH".into(), self.host.path("bin").into_os_string())];
        Gh::new(&env, self.host.core.accounts.processes().clone(), limits)
    }

    /// The list calls, without what comes before the limit or the branch.
    fn lists(&self) -> Vec<String> {
        self.calls().iter().filter_map(|call| call.strip_prefix("pr list --state=all ").map(str::to_owned)).collect()
    }
}

/// Whether a process is still there. Signal 0 only asks.
fn running(pid: &str) -> bool {
    Command::new("/bin/kill").args(["-0", pid]).output().unwrap().status.success()
}

#[tokio::test]
async fn a_gh_past_the_wait_runs_on_to_its_end_and_no_other_starts_beside_it() {
    let rig = Rig::new().await;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.answers("slow", "5");
    let time = clock();
    let work = rig.service_with(limits(Duration::from_secs(1), Duration::from_secs(60)), &[], time.clone());
    let first = rig.item(&work, "One").await.item_id;
    let second = rig.item(&work, "Two").await.item_id;
    refresh(&work, &[&first]).await;
    assert!(rig.host.log().contains("work items: gh sign-in check timed out: deadline_exceeded"), "{}", rig.host.log());
    // The one still running holds the turn: nothing is started beside it.
    refresh(&work, &[&second]).await;
    assert_eq!((rig.calls().len(), rig.finished()), (1, false));
    until("the gh that was waited for no longer ran to its end", || rig.finished()).await;

    time.advance(Duration::from_secs(61));
    refresh(&work, &[&first]).await;
    assert_eq!(work.prs.of(&first).len(), 1);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_close_gives_a_running_gh_its_deadline_and_stops_it_then() {
    let rig = Rig::new().await;
    rig.answers("slow", "3");
    let work = rig.service_with(limits(Duration::from_secs(600), Duration::from_secs(600)), &[], clock());
    let id = rig.item(&work, "Rework").await.item_id;
    work.prs.schedule(vec![id.clone()]).unwrap();
    until("gh was asked", || !rig.calls().is_empty()).await;
    work.close(Duration::from_secs(60)).await;
    assert!(rig.finished(), "a close within the deadline signals nothing");

    rig.answers("hang", "");
    let work = rig.service_with(limits(Duration::from_secs(600), Duration::from_secs(600)), &[], clock());
    work.prs.schedule(vec![id.clone()]).unwrap();
    let child = rig.child().await;
    work.close(Duration::from_millis(300)).await;
    until("the child outlived the close", || !running(&child)).await;
    // Closed, it starts no more.
    assert!(work.prs.schedule(vec![id]).unwrap().scheduled.is_empty());
    rig.stop().await;
}

#[tokio::test]
async fn a_gh_past_its_hard_limit_is_stopped_with_its_children() {
    let rig = Rig::new().await;
    rig.answers("hang", "");
    // Long enough for the script to start on a loaded machine.
    let work = rig.service_with(limits(Duration::from_secs(1), Duration::from_secs(3)), &[], clock());
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    let child = rig.child().await;
    until("the child outlived the hard limit", || !running(&child)).await;
    // Not asked again at once.
    assert!(refresh(&work, &[&id]).await.is_empty());
    work.close(WAIT).await;
    rig.stop().await;
}

const GOOD: &str = r#"{"state":"success","active":true}"#;
/// What gh says of a token GitHub refused, and of a machine with no network.
const REFUSED: &str = r#"{"state":"error","active":true,"error":"HTTP 401: Bad credentials (https://api.github.com/)"}"#;
const OFFLINE: &str = r#"{"state":"error","active":true,"error":"Get \"https://api.github.com/\": dial tcp: connection refused"}"#;

#[tokio::test]
async fn gh_is_judged_by_the_accounts_it_would_use_as_far_as_it_tells() {
    let hosts = |github: &str, corp: &str| format!(r#"{{"hosts":{{"github.com":[{github}],"ghe.corp":[{corp}]}}}}"#);
    let only = |state: &str| format!(r#"{{"hosts":{{"github.com":[{state}]}}}}"#);
    let auth = |text: String| vec![("auth.json", text)];
    let old = ("old-gh", String::new());
    let logged_out = ("logged-out", String::new());
    // The files, `GH_HOST`, what is concluded and whether the requests are then listed.
    let mut cases = vec![
        (auth(hosts(REFUSED, GOOD)), None, Reader::Ok, true),
        (auth(hosts(REFUSED, REFUSED)), None, Reader::GhLoggedOut, false),
        (auth(r#"{"hosts":{}}"#.to_owned()), None, Reader::GhLoggedOut, false),
        (auth(hosts(REFUSED, GOOD)), Some("GitHub.com"), Reader::GhLoggedOut, false),
        (auth(hosts(REFUSED, GOOD)), Some("ghe.corp"), Reader::Ok, true),
        (auth(only(r#"{"state":"refresh_expired","active":true}"#)), None, Reader::GhLoggedOut, false),
        // It cannot tell: nothing is concluded.
        (auth(only(r#"{"state":"timeout","active":true}"#)), None, Reader::Ok, false),
        (auth(only(OFFLINE)), None, Reader::Ok, false),
        (auth(hosts(REFUSED, OFFLINE)), None, Reader::Ok, false),
        (auth(only(r#"{"state":"error","error":"HTTP 502 (https://api.github.com/)"}"#)), None, Reader::Ok, false),
        (vec![old.clone()], None, Reader::Ok, true),
        (vec![old, logged_out.clone()], None, Reader::GhLoggedOut, false),
        // Something else than asked: by how the plain call ends.
        (vec![("auth.json", "{\"hosts\":[1]}".to_owned()), logged_out], None, Reader::GhLoggedOut, false),
    ];
    for (at, (files, host, expected, listed)) in cases.drain(..).enumerate() {
        let rig = Rig::new().await;
        for (name, text) in files {
            rig.answers(name, &text);
        }
        let more: Vec<(&str, &str)> = host.map(|host| ("GH_HOST", host)).into_iter().collect();
        let (work, _) = rig.service(WAIT, &more);
        let id = rig.item(&work, "Rework").await.item_id;
        refresh(&work, &[&id]).await;
        assert_eq!((work.prs.reader(), !rig.lists().is_empty()), (expected, listed), "case {at}: {:?}", rig.calls());
        work.close(WAIT).await;
        rig.stop().await;
    }
}

#[tokio::test]
async fn an_account_that_cannot_be_checked_leaves_what_was_read() {
    let rig = Rig::new().await;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    rig.answers("auth.json", &format!(r#"{{"hosts":{{"github.com":[{OFFLINE}]}}}}"#));
    clock.advance(Duration::from_secs(5 * 60));
    refresh(&work, &[&id]).await;
    assert_eq!((work.prs.reader(), work.prs.of(&id).len()), (Reader::Ok, 1));
    let log = rig.host.log();
    assert!(log.contains("work items: gh sign-in check failed: unavailable") && !log.contains("dial tcp"), "{log}");
    assert!(!log.contains("api.github.com"), "{log}");
    work.close(WAIT).await;
    rig.stop().await;
}

/// Once while nothing stops the `gh` yet, and once while its hard limit is stopping it gently.
#[tokio::test]
async fn a_gh_that_ignores_a_gentle_stop_is_killed_by_the_close() {
    for (hard, stopping) in [(600, false), (3, true)] {
        let rig = Rig::new().await;
        rig.answers("hang", "");
        rig.answers("deaf", "");
        let gh = Arc::new(rig.gh(limits(Duration::from_secs(1), Duration::from_secs(hard))));
        let (asking, root) = (Arc::clone(&gh), rig.repo.clone());
        let asked = tokio::spawn(async move { asking.signed_in(&root).await });
        let child = rig.child().await;
        if stopping {
            until("the gentle stop did not begin", || rig.repo.join(".fake-gh/asked").exists()).await;
        }
        let began = Instant::now();
        gh.close(Duration::from_millis(300)).await;
        // Asked before anything else can run: the close itself waited for the end.
        assert!(gh.idle(), "the close returned with the gh alive");
        // The gentle steps alone take ten seconds.
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
        assert!(!running(&child), "the child of gh outlived the close");
        assert!(asked.await.unwrap().is_err());
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_repository_keeps_to_the_limit_that_fitted_and_tries_a_larger_one_now_and_then() {
    let long = format!("[{}]", "\n".repeat(1100 * 1024));
    let rig = Rig::new().await;
    rig.answers("list.json", &long);
    rig.answers("list-30.json", "[]");
    let gh = rig.gh(Limits::waiting(WAIT));
    let later = tokio::time::Instant::now() + Duration::from_secs(600);
    let asked = || async {
        let before = rig.lists().len();
        assert!(gh.of_repository(&rig.repo, later).await.is_ok());
        rig.lists().split_off(before)
    };
    assert_eq!(asked().await, ["--limit=100", "--limit=30"]);
    for turn in 0..10 {
        assert_eq!(asked().await, ["--limit=30"], "turn {turn}");
    }
    assert_eq!(asked().await, ["--limit=100", "--limit=30"]);
    assert_eq!(asked().await, ["--limit=30"]);
    // Once the larger one fits again it stays.
    rig.answers("list.json", "[]");
    for _ in 0..9 {
        asked().await;
    }
    assert_eq!(asked().await, ["--limit=100"]);
    assert_eq!(asked().await, ["--limit=100"]);
    rig.stop().await;
}

#[tokio::test]
async fn nothing_is_asked_again_after_the_time_of_the_refresh() {
    let long = format!("[{}]", "\n".repeat(1100 * 1024));
    let rig = Rig::new().await;
    rig.answers("list.json", &long);
    rig.answers("head-feat_other.json", &long);
    let gh = rig.gh(Limits::waiting(WAIT));
    let past = tokio::time::Instant::now();
    assert_eq!(gh.of_repository(&rig.repo, past).await.err(), Some(Failed::TooLarge));
    assert_eq!(gh.of_branch(&rig.repo, "feat/other", past).await.err(), Some(Failed::TooLarge));
    assert_eq!(rig.lists(), ["--limit=100", "--head=feat/other"]);
    rig.stop().await;
}

#[tokio::test]
async fn gh_looks_nowhere_relative_and_speaks_plainly() {
    let rig = Rig::new().await;
    let bin = rig.host.path("bin");
    let path = format!("./planted:{}:also/planted", bin.display());
    let more = [("PATH", path.as_str()), ("HOME", "planted-home"), ("GH_CONFIG_DIR", "cfg"), ("XDG_CONFIG_HOME", "xdg")];
    let (work, _) = rig.service(WAIT, &more);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    let value = |name: &str| env.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
    assert_eq!(value("PATH"), bin.to_str());
    assert_eq!((value("HOME"), value("GH_CONFIG_DIR"), value("XDG_CONFIG_HOME")), (None, None, None), "{env}");
    assert_eq!((value("LC_ALL"), value("GH_TELEMETRY")), (Some("C"), Some("false")));
    work.close(WAIT).await;

    let (work, _) = rig.service(WAIT, &[("GH_CONFIG_DIR", "/made/up")]);
    let id = rig.item(&work, "Again").await.item_id;
    refresh(&work, &[&id]).await;
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    assert!(env.contains("GH_CONFIG_DIR=/made/up\n"), "{env}");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_gh_ended_by_a_signal_gave_nothing() {
    let rig = Rig::new().await;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.answers("killed", "");
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    assert!(work.prs.of(&id).is_empty());
    assert!(rig.host.log().contains("work items: gh failed: unavailable"), "{}", rig.host.log());
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn an_answer_over_the_cap_is_asked_again_for_fewer_requests() {
    // Many short lines: only the cap on the whole output stops them.
    let long = format!("[{}]", "\n".repeat(1100 * 1024));
    let rig = Rig::new().await;
    rig.answers("list.json", &long);
    rig.answers("list-30.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start")));
    rig.answers("head-feat_other.json", &long);
    rig.answers("head-feat_other-10.json", &format!("[{}]", listed(7, "feat/other", "by branch")));
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    link_branch(&work, &id, "app:feat/other").await;
    refresh(&work, &[&id]).await;
    assert_eq!(rig.lists(), ["--limit=100", "--limit=30", "--head=feat/other", "--head=feat/other --limit=10"]);
    assert_eq!(work.prs.of(&id).len(), 2);
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_line_over_the_cap_is_given_up_without_waiting_for_its_end() {
    let rig = Rig::new().await;
    rig.answers("endless", "");
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    assert_eq!(rig.lists(), ["--limit=100", "--limit=30", "--limit=10"]);
    let log = rig.host.log();
    assert!(log.contains("work items: gh printed more than is read: unavailable") && !log.contains("timed out"), "{log}");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn no_unsafe_branch_name_reaches_gh() {
    let rig = Rig::new().await;
    let gh = rig.gh(Limits::waiting(WAIT));
    let until = tokio::time::Instant::now() + Duration::from_secs(600);
    for name in ["-evil", "--repo=x/y", "a..b", ""] {
        assert_eq!(gh.of_branch(&rig.repo, name, until).await.err(), Some(Failed::Unavailable), "{name:?}");
    }
    assert!(rig.calls().is_empty());
    assert!(gh.of_branch(&rig.repo, "feat/fine", until).await.is_ok_and(|prs| prs.is_empty()));
    assert_eq!(rig.lists(), ["--head=feat/fine"]);
    rig.stop().await;
}
