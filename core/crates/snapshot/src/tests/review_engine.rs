//! A shadow repository is kept through churn, git reads only the directory that was checked, sizes
//! are looked at where the content is read, and no call keeps another waiting or pays for it.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_transcript::{TURN_DIFF_COMPLETE, TURN_DIFF_PARTIAL};

#[cfg(target_os = "linux")]
use super::stubs::real;
use super::stubs::{config, files, Signal};
use super::{held, shadow, turns, write, Fixture};
use crate::limits::Limits;
use crate::turns::Root;

#[tokio::test(flavor = "multi_thread")]
async fn a_project_that_changes_under_the_snapshot_keeps_its_shadow() {
    let fx = Fixture::new();
    // A pack and loose objects: the check of a healthy shadow finds nothing in either.
    for n in 0..300 {
        write(&fx.tree, &format!("many/{n}"), format!("{n}\n"));
    }
    write(&fx.tree, "a", "1\n");
    let arm = "*update-index*) if [ -e \"$T/flag\" ]; then exit 128; fi ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    turns.discard(&id);
    turns.maintain().await.unwrap();
    write(&fx.tree, "a", "loose\n");
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    turns.discard(&id);
    let kept = shadow(&fx.data, &fx.tree).join("sentinel");
    std::fs::write(&kept, "").unwrap();
    write(&fx.tree, "a", "2\n");
    write(&fx.temp.0, "flag", "");
    assert_eq!(turns.begin("s", &fx.roots()).await.unwrap_err().code(), Code::Unavailable);
    std::fs::remove_file(fx.temp.0.join("flag")).unwrap();
    turns.begin("s", &fx.roots()).await.unwrap();
    assert!(kept.exists(), "the shadow was made anew");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_swapped_for_a_link_while_git_runs_gives_nothing_of_the_other_one() {
    const OUTSIDE: &str = "CONTENT-FROM-ELSEWHERE";
    for changed in [false, true] {
        let fx = Fixture::new();
        write(&fx.tree, "a", "1\n");
        write(&fx.temp.0, "outside/a", OUTSIDE);
        // As a git that looks the path of the directory up again after it started: it is told the
        // path, which by then leads elsewhere.
        let arm = format!(
            "*update-index*) if [ -e \"$T/flag\" ]; then rm \"$T/flag\"; mv \"$T/work\" \"$T/moved\"; \
             ln -s \"$T/outside\" \"$T/work\"; fi; shift; exec '{}' \"--git-dir=$G\" \"--work-tree=$T/work\" \"$@\" ;;",
            real().display()
        );
        let (turns, _) = turns(config(&fx, Limits::default(), &arm).await);
        let shadow = shadow(&fx.data, &fx.tree);
        if changed {
            turns.discard(&turns.begin("s", &fx.roots()).await.unwrap());
            write(&fx.tree, "a", "2\n");
        }
        write(&fx.temp.0, "flag", "");
        // Whether the snapshot is kept or not.
        let _ = turns.begin("s", &fx.roots()).await;
        assert!(!fx.temp.0.join("flag").exists(), "the swap did not happen");
        assert!(!held(&shadow, OUTSIDE), "changed: {changed}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_turn_stores_nothing() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "1\n");
    let arm = "*fast-import*|*update-index*|*write-tree*) if [ -e \"$T/flag\" ]; then exit 128; fi ;;";
    let (turns, _) = turns(config(&fx, Limits::default(), arm).await);
    turns.discard(&turns.begin("s", &fx.roots()).await.unwrap());
    write(&fx.temp.0, "flag", "");
    let id = turns.begin("s", &fx.roots()).await.unwrap();
    assert_eq!(turns.end("s", "t", Some(&id)).await.metadata.status, TURN_DIFF_COMPLETE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damage_check_slower_than_a_turn_has_is_left_to_priming_and_clean_up() {
    let fx = Fixture::new();
    write(&fx.tree, "a", "0\n");
    let arm = "*fsck*) echo >>\"$T/checks\"; if [ -e \"$T/stuck\" ]; then exec sleep 600; fi ;;\n\
               *write-tree*) if [ -e \"$T/flag\" ]; then exit 128; fi ;;";
    let limits = Limits { turn_cap: std::time::Duration::from_secs(8), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, arm).await);
    let checks = || std::fs::read_to_string(fx.temp.0.join("checks")).unwrap_or_default().lines().count();
    turns.discard(&turns.begin("s", &fx.roots()).await.unwrap());
    for (round, clean_up) in [true, false].into_iter().enumerate() {
        write(&fx.tree, "a", format!("{round}a\n"));
        write(&fx.temp.0, "flag", "");
        write(&fx.temp.0, "stuck", "");
        assert_eq!(turns.begin("s", &fx.roots()).await.unwrap_err().code(), Code::Unavailable);
        std::fs::remove_file(fx.temp.0.join("flag")).unwrap();
        // No turn waits for that check again.
        turns.discard(&turns.begin("s", &fx.roots()).await.unwrap());
        assert_eq!(checks(), 2 * round + 1);
        std::fs::remove_file(fx.temp.0.join("stuck")).unwrap();
        if clean_up {
            turns.maintain().await.unwrap();
        } else {
            turns.warm(&fx.roots()).await.unwrap();
        }
        // One that ended lets a turn check again.
        assert_eq!(checks(), 2 * round + 2, "clean-up: {clean_up}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_grows_after_the_plan_is_not_read_in_any_way() {
    const GROWN: &str = "GROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWNGROWN";
    for new in [0, 300] {
        let fx = Fixture::new();
        write(&fx.tree, "tracked", "1\n");
        write(&fx.tree, "gone", "1\n");
        // Grows when git is told what was removed: after the plan, before anything is read.
        let arm = format!(
            "*update-index*--force-remove*) if [ -e \"$T/flag\" ]; then rm \"$T/flag\"; \
             for f in \"$T/work/tracked\" \"$T/work/n0\"; do [ -e \"$f\" ] && echo {GROWN} >>\"$f\"; done; fi ;;"
        );
        let limits = Limits { max_file_bytes: 32, ..Limits::default() };
        let (turns, _) = turns(config(&fx, limits, &arm).await);
        let id = turns.begin("s", &fx.roots()).await.unwrap();
        write(&fx.tree, "tracked", "2\n");
        std::fs::remove_file(fx.tree.join("gone")).unwrap();
        for n in 0..new {
            write(&fx.tree, &format!("n{n}"), format!("{n}\n"));
        }
        write(&fx.temp.0, "flag", "");
        let end = turns.end("s", "t", Some(&id)).await;
        assert!(!fx.temp.0.join("flag").exists());
        // Not even the start of what it grew to.
        assert!(!held(&shadow(&fx.data, &fx.tree), &GROWN[..10]), "new files: {new}");
        assert_eq!(end.metadata.status, TURN_DIFF_PARTIAL);
        assert!(!files(&end).contains(&"tracked".to_owned()));
    }
}

/// A git that does not answer for a directory whose name starts with `slow`, while `$T/flag` is
/// there, and says so.
const STUCK: &str = "*/slow*ls-files*) if [ -e \"$T/flag\" ]; then echo >\"$T/started\"; exec sleep 600; fi ;;";

fn dirs(fx: &Fixture, names: &[&str]) -> Vec<Root> {
    names
        .iter()
        .map(|name| {
            let dir = fx.temp.0.join(name);
            write(&dir, "f", "1\n");
            Root { label: (*name).to_owned(), path: dir }
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn priming_slow_directories_leaves_a_place_for_a_turn() {
    let fx = Fixture::new();
    let slow = dirs(&fx, &["slow1", "slow2", "slow3", "slow4"]);
    write(&fx.tree, "a", "1\n");
    write(&fx.temp.0, "flag", "");
    let started = Signal::new(&fx.temp.0.join("started"));
    let limits = Limits { concurrency: 2, turn_cap: std::time::Duration::from_secs(20), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, STUCK).await);
    let turns = Arc::new(turns);
    let host = Arc::clone(&turns);
    let priming = tokio::spawn(async move { host.warm(&slow).await });
    started.wait(1).await;
    turns.begin("s", &fx.roots()).await.unwrap();
    assert!(!priming.is_finished());
    priming.abort();
    let _ = priming.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_call_with_slow_directories_leaves_a_place_for_another() {
    let fx = Fixture::new();
    let slow = dirs(&fx, &["slow1", "slow2", "slow3", "slow4"]);
    write(&fx.tree, "a", "1\n");
    write(&fx.temp.0, "flag", "");
    let started = Signal::new(&fx.temp.0.join("started"));
    let limits = Limits { concurrency: 4, turn_cap: std::time::Duration::from_secs(20), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, STUCK).await);
    let turns = Arc::new(turns);
    let host = Arc::clone(&turns);
    let other = tokio::spawn(async move { host.begin("a", &slow).await });
    started.wait(3).await;
    turns.begin("s", &fx.roots()).await.unwrap();
    assert!(!other.is_finished(), "this turn waited for the other one");
    other.abort();
    let _ = other.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_a_repository_is_not_the_directory_being_slow() {
    let fx = Fixture::new();
    let slow = dirs(&fx, &["slow"]);
    write(&fx.temp.0, "flag", "");
    let started = Signal::new(&fx.temp.0.join("started"));
    let limits = Limits { turn_cap: std::time::Duration::from_secs(3), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, STUCK).await);
    let turns = Arc::new(turns);
    let (host, roots) = (Arc::clone(&turns), slow.clone());
    let priming = tokio::spawn(async move { host.warm(&roots).await });
    started.wait(1).await;
    assert_eq!(turns.begin("s", &slow).await.unwrap_err().code(), Code::DeadlineExceeded);
    priming.abort();
    let _ = priming.await;
    std::fs::remove_file(fx.temp.0.join("flag")).unwrap();
    turns.begin("s", &slow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_times_out_early_in_the_cap_does_not_leave_the_directory_out() {
    let fx = Fixture::new();
    let slow = dirs(&fx, &["slow"]);
    write(&fx.temp.0, "flag", "");
    let _started = Signal::new(&fx.temp.0.join("started"));
    let limits =
        Limits { git_timeout: std::time::Duration::from_secs(3), turn_cap: std::time::Duration::from_secs(60), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, STUCK).await);
    assert_eq!(turns.begin("s", &slow).await.unwrap_err().code(), Code::DeadlineExceeded);
    std::fs::remove_file(fx.temp.0.join("flag")).unwrap();
    turns.begin("s", &slow).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_directory_left_out_after_a_cap_says_why() {
    let fx = Fixture::new();
    let mut roots = dirs(&fx, &["slow"]);
    write(&fx.temp.0, "flag", "");
    let _started = Signal::new(&fx.temp.0.join("started"));
    let limits = Limits { turn_cap: std::time::Duration::from_secs(3), ..Limits::default() };
    let (turns, _) = turns(config(&fx, limits, STUCK).await);
    assert_eq!(turns.begin("s", &roots).await.unwrap_err().code(), Code::DeadlineExceeded);
    roots.extend(dirs(&fx, &["ok"]));
    let id = turns.begin("s", &roots).await.unwrap();
    let left = turns.left_out(&id);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].label, "slow");
    assert!(left[0].reason.contains("used up the time cap 1 time(s)"), "{}", left[0].reason);
    write(&fx.temp.0.join("ok"), "f", "2\n");
    let end = turns.end("s", "t", Some(&id)).await;
    assert_ne!(end.metadata.status, TURN_DIFF_COMPLETE);
}
