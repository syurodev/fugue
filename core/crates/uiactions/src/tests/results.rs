//! The result store: its bounds, who may read or open a result, and when it is dropped.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::{Mark, NewResult, Verb, MAX_HOST_RESULT_BYTES, MAX_MODULE_RESULT_BYTES, MAX_SESSION_RESULTS, SESSION_LIMIT};

const MIB: usize = 1 << 20;
/// For the tests that ask the store itself.
const HELD: Mark = Mark { unlock: 1, run: 1 };

/// An empty target on the first screen of each fake module.
fn made(mark: Mark, session: &str, module: &str, size: usize) -> NewResult {
    let (screen, workspace) = match module {
        "example" => ("example.editor", "w1"),
        _ => ("sample.bundle", "w1"),
    };
    NewResult {
        mark,
        session_id: session.to_string(),
        workspace_id: workspace.to_string(),
        screen,
        target: Target::default(),
        content: vec![7; size],
    }
}

/// With the mark of now.
fn of(f: &Fixture, session: &str, module: &str, size: usize) -> NewResult {
    made(f.service.mark(session).unwrap(), session, module, size)
}

fn put(f: &Fixture, session: &str, module: &str, size: usize) -> String {
    f.service.put_result(of(f, session, module, size)).unwrap()
}

fn kept(f: &Fixture, module: &str, id: &str) -> bool {
    f.service.result(module, "w1", id).is_some()
}

#[test]
fn uia_e28_a_session_keeps_twenty_results_of_a_module() {
    let f = fixture();
    let other_session = put(&f, "s2", "example", 1);
    let other_module = put(&f, "s1", "sample", 1);
    let ids: Vec<String> = (0..=MAX_SESSION_RESULTS).map(|_| put(&f, "s1", "example", 1)).collect();
    let left: Vec<bool> = ids.iter().map(|id| kept(&f, "example", id)).collect();
    assert!(!left[0] && left[1..].iter().all(|kept| *kept), "{left:?}");
    assert!(kept(&f, "example", &other_session) && kept(&f, "sample", &other_module));
}

#[test]
fn uia_e28_a_module_at_its_bytes_drops_the_sessions_own_first_and_then_its_oldest() {
    let f = fixture();
    let older = put(&f, "s2", "example", 6 * MIB);
    let own = put(&f, "s1", "example", 6 * MIB);
    let small = put(&f, "s1", "sample", MIB);
    // Past 16 MiB: the session gives up its own, though another's is older.
    let next = put(&f, "s1", "example", 6 * MIB);
    assert!(kept(&f, "example", &older) && !kept(&f, "example", &own) && kept(&f, "example", &next));
    // A session with nothing of its own takes the oldest of the module.
    let third = put(&f, "s3", "example", 6 * MIB);
    assert!(!kept(&f, "example", &older) && kept(&f, "example", &next) && kept(&f, "example", &third));
    assert!(kept(&f, "sample", &small));
}

/// Its own go first, and the oldest of the others after them, each counted once.
#[test]
fn uia_e28_a_put_that_needs_more_than_its_sessions_own_takes_the_modules_oldest_too() {
    let f = fixture();
    let own = put(&f, "s1", "example", 8 * MIB);
    let other = put(&f, "s2", "example", 8 * MIB);
    let whole = put(&f, "s1", "example", MAX_MODULE_RESULT_BYTES);
    assert!(!kept(&f, "example", &own) && !kept(&f, "example", &other) && kept(&f, "example", &whole));
}

#[test]
fn uia_e28_a_content_past_the_share_of_a_module_is_refused_and_drops_nothing() {
    let f = fixture();
    let before = put(&f, "s1", "example", 1);
    assert!(f.service.put_result(of(&f, "s1", "example", MAX_MODULE_RESULT_BYTES + 1)).is_err());
    assert!(kept(&f, "example", &before));
    let whole = put(&f, "s1", "example", MAX_MODULE_RESULT_BYTES);
    assert_eq!(f.service.result("example", "w1", &whole).unwrap().len(), MAX_MODULE_RESULT_BYTES);
    assert!(!kept(&f, "example", &before));
}

#[test]
fn uia_e28_a_module_that_fills_its_share_drops_nothing_of_another() {
    let f = fixture();
    let small: Vec<String> = (0..3).map(|_| put(&f, "s1", "sample", MIB)).collect();
    for round in 0..40 {
        put(&f, &format!("s{}", round % 3), "example", MIB);
    }
    assert!(small.iter().all(|id| kept(&f, "sample", id)));
}

/// The host bound needs more modules than the fakes, so the store is asked directly.
fn keep(results: &Results, module: &'static str, size: usize) -> String {
    results.put(module, made(HELD, "s1", "example", size), || Some(HELD)).unwrap()
}

fn held(results: &Results, module: &str, id: &str) -> bool {
    results.content(module, "w1", id).is_some()
}

#[test]
fn uia_e28_at_the_bound_of_the_host_the_module_that_holds_most_gives_up_its_oldest() {
    assert_eq!(MAX_HOST_RESULT_BYTES, 4 * MAX_MODULE_RESULT_BYTES);
    let results = Results::new(Arc::new(OsRandom));
    // The oldest of all belongs to the smallest module.
    let small = keep(&results, "e", MIB);
    let large: Vec<[String; 2]> = ["a", "b", "c"].map(|module| [(); 2].map(|()| keep(&results, module, 8 * MIB))).into();
    let last = keep(&results, "d", 15 * MIB);
    assert!(held(&results, "e", &small) && held(&results, "a", &large[0][0]));
    // One MiB past the host: the first of the three that hold 16 goes, not the older small one.
    let more = keep(&results, "e", MIB);
    assert!(!held(&results, "a", &large[0][0]) && held(&results, "a", &large[0][1]) && held(&results, "b", &large[1][0]));
    assert!(held(&results, "e", &small) && held(&results, "e", &more) && held(&results, "d", &last));
}

#[test]
fn uia_e28_the_result_just_put_stays_also_when_its_module_holds_most() {
    let results = Results::new(Arc::new(OsRandom));
    let four = ["a", "b", "c", "d"].map(|module| keep(&results, module, 13 * MIB));
    let newest = keep(&results, "e", 16 * MIB);
    assert!(held(&results, "e", &newest) && !held(&results, "a", &four[0]));
    assert!(held(&results, "b", &four[1]) && held(&results, "c", &four[2]) && held(&results, "d", &four[3]));
}

#[test]
fn an_id_is_random_and_not_a_sequence() {
    let f = fixture();
    let ids: Vec<String> = (0..MAX_SESSION_RESULTS).map(|_| put(&f, "s1", "example", 1)).collect();
    assert!(ids.iter().all(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())), "{ids:?}");
    // Proves only that an id is no counter and no time: those share their start. That it cannot be
    // guessed rests on the random source.
    let starts: std::collections::HashSet<&str> = ids.iter().map(|id| &id[..8]).collect();
    assert_eq!(starts.len(), ids.len(), "{ids:?}");
}

#[test]
fn a_result_is_kept_only_for_a_registered_screen_and_a_fitting_target() {
    let f = fixture();
    let unknown = NewResult { screen: "example.none", ..of(&f, "s1", "example", 1) };
    let half = NewResult { target: Target::default().with("id", "1"), ..of(&f, "s1", "example", 1) };
    assert!(f.service.put_result(unknown).is_err() && f.service.put_result(half).is_err());
}

fn open(f: &Fixture, session: &str, screen: &str, id: &str) -> Result<Status, Refusal> {
    run(f.service.open_result(session, screen, id))
}

#[test]
fn an_open_by_result_id_carries_the_id_and_the_kept_target_and_reads_nothing() {
    let f = fixture();
    // No such item, and `far` would wait for a click: so this proves that nothing is resolved.
    let target = item("far", "9");
    let id = f.service.put_result(NewResult { target: target.clone(), ..of(&f, "s1", "example", 1) }).unwrap();
    assert_eq!(open(&f, "s1", "example.editor", &id).unwrap(), Status::Delivered);
    let events = lock(&f.host.events);
    let event = events.first().unwrap();
    assert_eq!((event.result_id.as_str(), &event.target, event.load), (id.as_str(), &target, Load::Auto));
    assert!(event.draft.is_empty() && !event.opened_by_session);
    // The delivery is handed the unlock of now: that is what lets the host drop it after a lock.
    assert_eq!(*lock(&f.host.marks), [Some(7)]);
    let audit = lock(&f.host.audit);
    assert_eq!((audit[0].verb, audit[0].screen, audit[0].result), (Verb::Open, "example.editor", "delivered"));
    assert!(!format!("{:?}", audit[0]).contains(&id));
}

#[test]
fn an_open_by_result_id_is_no_open_of_the_item_itself() {
    let f = fixture();
    let target = item("a", "1");
    let id = f.service.put_result(NewResult { target: target.clone(), ..of(&f, "s1", "example", 1) }).unwrap();
    open(&f, "s1", "example.editor", &id).unwrap();
    // A draft for the item is still asked about by the app.
    run(f.service.prefill("s1", "example.editor", target, draft(&[("title", text("a"))]))).unwrap();
    assert!(!lock(&f.host.events)[1].opened_by_session);
}

#[test]
fn uia_e28_a_result_of_another_session_is_unknown_as_one_that_never_was() {
    let f = fixture();
    let id = put(&f, "s1", "example", 1);
    let unknown = (Code::UnknownResult, String::new());
    assert_eq!(why(open(&f, "s2", "example.editor", &id)), unknown, "another session");
    assert_eq!(why(open(&f, "w2-s", "example.editor", &id)), unknown, "another workspace");
    assert_eq!(why(open(&f, "s1", "sample.bundle", &id)), unknown, "another screen");
    assert_eq!(why(open(&f, "s1", "example.editor", "0123456789abcdef0123456789abcdef")), unknown, "never");
    // The same session id in another workspace.
    let moved = NewResult { workspace_id: "w2".to_string(), ..of(&f, "s3", "example", 1) };
    let moved = f.service.put_result(moved).unwrap();
    assert_eq!(why(open(&f, "s3", "example.editor", &moved)), unknown);
    assert!(lock(&f.host.events).is_empty());
    assert!(f.service.result("example", "w2", &id).is_none() && f.service.result("sample", "w1", &id).is_none());
    assert!(kept(&f, "example", &id));
}

#[test]
fn uia_e23_a_lock_drops_every_result_and_none_is_kept_while_locked() {
    let f = fixture();
    let id = put(&f, "s1", "example", 1);
    let new = of(&f, "s1", "example", 1);
    *lock(&f.host.mark) = None;
    f.results.forget();
    assert!(!kept(&f, "example", &id));
    assert!(f.service.mark("s1").is_none() && f.service.put_result(new).is_err());
    assert_eq!(why(open(&f, "s1", "example.editor", &id)).0, Code::VaultLocked);
    *lock(&f.host.mark) = Some(8);
    assert_eq!(why(open(&f, "s1", "example.editor", &id)).0, Code::UnknownResult);
}

#[test]
fn uia_e23_data_read_before_a_lock_is_not_kept_after_the_unlock() {
    let f = fixture();
    let new = of(&f, "s1", "example", 1);
    // Locked and open again while the tool was reading.
    *lock(&f.host.mark) = Some(9);
    f.results.forget();
    assert!(f.service.put_result(new).is_err());
    assert!(f.service.put_result(of(&f, "s1", "example", 1)).is_ok());
}

#[test]
fn the_end_of_a_session_drops_its_results_alone_and_keeps_none_after() {
    let f = fixture();
    let (gone, other) = (put(&f, "s1", "example", 1), put(&f, "s2", "example", 1));
    let new = of(&f, "s1", "example", 1);
    lock(&f.host.runs).insert("s1".to_string(), None);
    f.service.end_session("s1");
    assert!(!kept(&f, "example", &gone) && kept(&f, "example", &other));
    // A tool of it that was still running.
    assert!(f.service.mark("s1").is_none() && f.service.put_result(new).is_err());
}

#[test]
fn data_read_in_an_ended_run_is_not_kept_in_the_next_one() {
    let f = fixture();
    let new = of(&f, "s1", "example", 1);
    // Ended and resumed while the tool was reading: the same id, another run.
    f.service.end_session("s1");
    lock(&f.host.runs).insert("s1".to_string(), Some(2));
    assert!(f.service.put_result(new).is_err());
    assert!(f.service.put_result(of(&f, "s1", "example", 1)).is_ok());
}

/// Else a lock or an end between the question and the insert would leave the result behind.
#[test]
fn the_mark_of_a_put_is_asked_under_the_lock_of_the_store() {
    let f = fixture();
    let new = of(&f, "s1", "example", 1);
    let (results, locked) = (Arc::clone(&f.results), Arc::new(AtomicBool::new(false)));
    let seen = Arc::clone(&locked);
    *lock(&f.host.on_run) = Some(Box::new(move || seen.store(results.is_locked(), Ordering::SeqCst)));
    f.service.put_result(new).unwrap();
    assert!(locked.load(Ordering::SeqCst));
}

#[test]
fn an_open_by_result_id_counts_against_the_limit_and_obeys_a_mute() {
    let f = fixture();
    let id = put(&f, "s1", "example", 1);
    run(f.service.mute("s1", "example.editor", Target::default())).unwrap();
    for _ in 0..SESSION_LIMIT {
        assert_eq!(open(&f, "s1", "example.editor", &id).unwrap(), Status::Declined);
    }
    assert_eq!(why(open(&f, "s1", "example.editor", &id)).0, Code::RateLimited);
}
