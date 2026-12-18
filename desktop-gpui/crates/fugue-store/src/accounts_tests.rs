//! The store's events: when a view must empty a code field (FUG-390). Run on the GPUI test context.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_hostlink::{AccountsUpdate, LoginProgress, RpcFailure};
use gpui::{AppContext as _, TestAppContext};

use crate::accounts::{AccountsEvent, AccountsStore};

fn progress(state: &str, id: &str) -> LoginProgress {
    LoginProgress { vendor: "claude".into(), login_id: id.into(), state: state.into(), prompt: String::new() }
}

fn watch(cx: &mut TestAppContext) -> (gpui::Entity<AccountsStore>, Rc<RefCell<Vec<AccountsEvent>>>) {
    let store = cx.new(|_| AccountsStore::new(None));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&store, move |_, event: &AccountsEvent, _| seen.borrow_mut().push(event.clone())).detach());
    (store, events)
}

fn running(store: &gpui::Entity<AccountsStore>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        store.update(cx, |s, cx| {
            s.apply(AccountsUpdate::LoginSnapshot { incarnation: "i".into(), logins: vec![progress("waiting", "l1")] }, cx);
        });
    });
}

fn submitted(store: &gpui::Entity<AccountsStore>, result: Result<(), RpcFailure>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        store.update(cx, |s, cx| {
            s.state_mut_for_test().begin_submit_code("claude", "cmd-1");
            s.apply(AccountsUpdate::CodeSubmitted { vendor: "claude".into(), login_id: "l1".into(), result }, cx);
        });
    });
}

#[gpui::test]
fn a_transient_failure_keeps_the_field_and_the_command_id(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    running(&store, cx);
    submitted(&store, Err(RpcFailure { code: "unavailable".into() }), cx);
    assert!(events.borrow().is_empty(), "no event: the field keeps the text for the retry");
    cx.update(|cx| assert_eq!(store.read(cx).state().logins["claude"].pending_code_command_id, "cmd-1"));
}

#[gpui::test]
fn an_accepted_or_refused_code_spends_the_field(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    running(&store, cx);
    submitted(&store, Ok(()), cx);
    assert_eq!(*events.borrow(), vec![AccountsEvent::CodeAccepted { vendor: "claude".into() }]);
    events.borrow_mut().clear();
    submitted(&store, Err(RpcFailure { code: "invalid_argument".into() }), cx);
    assert_eq!(*events.borrow(), vec![AccountsEvent::CodeAccepted { vendor: "claude".into() }]);
}

#[gpui::test]
fn a_login_that_vanishes_ends_or_changes_id_clears_its_field(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    running(&store, cx);
    let apply = |update, cx: &mut TestAppContext| cx.update(|cx| store.update(cx, |s, cx| s.apply(update, cx)));
    apply(AccountsUpdate::LoginSnapshot { incarnation: "i".into(), logins: vec![progress("waiting", "l2")] }, cx);
    assert_eq!(events.borrow().len(), 1, "a new login id");
    apply(AccountsUpdate::LoginSnapshot { incarnation: "i".into(), logins: vec![] }, cx);
    assert_eq!(events.borrow().len(), 2, "a snapshot that drops the entry");
    apply(AccountsUpdate::LoginSnapshot { incarnation: "i".into(), logins: vec![progress("waiting", "l3")] }, cx);
    apply(AccountsUpdate::Progress(progress("succeeded", "l3")), cx);
    assert_eq!(events.borrow().len(), 3, "a login that ended");
}
