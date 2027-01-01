//! The same ask joins its request, and what waits for the end of one.

use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use super::request::{as_asked, ask, ends, ready, refused, start, state};
use super::*;
use crate::{End, Outcome, RequestState};

#[test]
fn uia_e22_the_same_ask_joins_its_request_until_the_agent_heard_the_end() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    assert_eq!(ask(&f, "s1", "New").unwrap(), id);
    assert_eq!(refused(ask(&f, "s1", "Other")), Code::AlreadyWaiting);
    // Another session asks for itself.
    assert_ne!(ask(&f, "s2", "New").unwrap(), id);
    let running = start(&f, &id, as_asked("New")).unwrap();
    assert_eq!(ask(&f, "s1", "New").unwrap(), id);
    running.finish(Outcome::ok());
    // Done and never read: the same ask gets it, and no second request is made.
    assert_eq!(ask(&f, "s1", "New").unwrap(), id);
    assert_eq!(state(&f, &id), Some(RequestState::Done));
    assert_ne!(ask(&f, "s1", "New").unwrap(), id);
    assert_eq!(lock(&f.host.asks).len(), 3);
}

#[test]
fn uia_e22_of_two_asks_at_once_one_request_is_made() {
    for (second_title, joins) in [("New", true), ("Other", false)] {
        let f = fixture();
        let (service, second) = (f.service.clone(), Arc::new(Mutex::new(None)));
        let kept = Arc::clone(&second);
        // The second call is whole while the first is still in its checks.
        *lock(&f.host.during) = Some(Box::new(move || {
            let sent = draft(&[("title", text(second_title))]);
            *lock(&kept) = Some(run(service.request("s1", "example.send", item("a", "1"), sent)));
        }));
        let first = ask(&f, "s1", "New");
        let second = lock(&second).take().unwrap().unwrap();
        // No other call gets between the second look and the entry at the owner. The run is asked
        // at the start, at the first look and at the second one, where the lock is held.
        let (host, service) = (f.host.clone(), f.service.clone());
        let second_look: During = Box::new(move || assert!(service.asking.try_lock().is_err()));
        let first_look: During = Box::new(move || *lock(&host.on_run) = Some(second_look));
        let host = f.host.clone();
        *lock(&f.host.on_run) = Some(Box::new(move || *lock(&host.on_run) = Some(first_look)));
        let service = f.service.clone();
        *lock(&f.host.on_ask) = Some(Box::new(move || assert!(service.asking.try_lock().is_err())));
        ask(&f, "s2", "New").unwrap();
        assert!(lock(&f.host.on_run).is_none() && lock(&f.host.on_ask).is_none());
        match joins {
            true => assert_eq!(first.unwrap(), second),
            false => assert_eq!(refused(first), Code::AlreadyWaiting),
        }
        assert_eq!(lock(&f.host.asks).len(), 2);
    }
}

#[test]
fn uia_e22_an_end_is_heard_only_once_an_answer_with_it_left() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let done = start(&f, &id, as_asked("New")).unwrap().finish(Outcome::ok().field("state", "open"));
    let read = || run(f.service.report("s1", &id)).unwrap();
    // Read, and the answer never left.
    assert!(read().heard.is_some());
    assert_eq!(ask(&f, "s1", "New").unwrap(), id);
    // It changed between the read and the answer, and once more after: the end was heard all the
    // same.
    let end = read().heard.unwrap();
    done.update("state", "kept");
    f.service.heard(end);
    done.update("state", "newest");
    assert_ne!(ask(&f, "s1", "New").unwrap(), id, "a new wish is not answered with an old end");
    // A read by id has the newest value.
    assert_eq!(read().body["outcome"]["fields"]["state"], "newest");
}

/// Counts how often a wait was woken.
#[derive(Default)]
struct Woken(AtomicUsize);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn uia_e22_a_waiting_call_is_woken() {
    type Then = fn(&Fixture, &str);
    let finish: Then = |f, id| drop(start(f, id, as_asked("New")).unwrap().finish(Outcome::ok()));
    let lose: Then = |f, id| drop(start(f, id, as_asked("New")).unwrap());
    let decline: Then = |f, id| ends(f, id, End::Declined);
    let newer: Then = |f, id| drop(f.service.wait(id));
    let session_ends: Then = |f, _| f.service.end_session("s1");
    for then in [finish, lose, decline, newer, session_ends] {
        let f = fixture();
        let id = ask(&f, "s1", "New").unwrap();
        let woken = Arc::new(Woken::default());
        let waker = Waker::from(Arc::clone(&woken));
        let mut context = Context::from_waker(&waker);
        let mut wait = pin!(f.service.wait(&id));
        assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
        then(&f, &id);
        assert_eq!(woken.0.load(Ordering::SeqCst), 1);
        assert_eq!(wait.as_mut().poll(&mut context), Poll::Ready(()));
    }
}

#[test]
fn uia_e22_an_end_that_came_while_the_agent_was_answered_is_still_to_be_heard() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    running.progress("half");
    *lock(&f.host.masking) = Some(Box::new(move || drop(running.finish(Outcome::ok()))));
    assert_eq!(state(&f, &id), Some(RequestState::Running));
    assert_eq!(ask(&f, "s1", "New").unwrap(), id);
}

#[test]
fn uia_e22_a_newer_wait_ends_the_older_and_the_end_ends_it() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let mut first = pin!(f.service.wait(&id));
    assert!(!ready(first.as_mut()));
    let mut second = pin!(f.service.wait(&id));
    assert!(ready(first.as_mut()) && !ready(second.as_mut()));
    let running = start(&f, &id, as_asked("New")).unwrap();
    assert!(!ready(second.as_mut()), "a running request is still waited for");
    running.finish(Outcome::ok());
    assert!(ready(second.as_mut()));
    assert!(ready(pin!(f.service.wait("never-asked"))));
}
