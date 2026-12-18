//! The store's events and the recovery key's life (FUG-400). Run on the GPUI test context.

use std::cell::RefCell;
use std::rc::Rc;

use fugue_hostlink::{NewSecret, SecretScope, SecretText, VaultFailure, VaultStatus, VaultUpdate};
use gpui::{AppContext as _, TestAppContext};

use crate::vault::{VaultEvent, VaultStore};
use crate::vault_model::{Gate, Op, Phase};

fn status(state: &str) -> VaultStatus {
    VaultStatus { state: state.into(), ..Default::default() }
}

/// A store that follows a host (so it gates) with no link thread behind it: commands go nowhere.
fn watch(cx: &mut TestAppContext) -> (gpui::Entity<VaultStore>, Rc<RefCell<Vec<VaultEvent>>>) {
    let store = cx.new(|_| VaultStore::new(Some(fugue_hostlink::Handle::closed())));
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| cx.subscribe(&store, move |_, event: &VaultEvent, _| seen.borrow_mut().push(*event)).detach());
    (store, events)
}

fn apply(store: &gpui::Entity<VaultStore>, update: VaultUpdate, cx: &mut TestAppContext) {
    cx.update(|cx| store.update(cx, |s, cx| s.apply(update, cx)));
}

fn gate(store: &gpui::Entity<VaultStore>, cx: &mut TestAppContext) -> Gate {
    cx.update(|cx| store.read(cx).gate())
}

#[gpui::test]
fn demo_mode_has_no_gate(cx: &mut TestAppContext) {
    let store = cx.new(|_| VaultStore::new(None));
    assert_eq!(gate(&store, cx), Gate::Open);
}

#[gpui::test]
fn a_host_store_is_closed_until_the_host_says_unlocked(cx: &mut TestAppContext) {
    let (store, _) = watch(cx);
    assert_eq!(gate(&store, cx), Gate::Loading);
    apply(&store, VaultUpdate::Status(Ok(status("locked"))), cx);
    assert_eq!(gate(&store, cx), Gate::Unlock);
    apply(&store, VaultUpdate::Status(Ok(status("unlocked"))), cx);
    assert_eq!(gate(&store, cx), Gate::Open);
}

#[gpui::test]
fn setup_holds_the_key_until_its_panel_closes_and_then_drops_it(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    apply(&store, VaultUpdate::Status(Ok(status("not_configured"))), cx);
    assert_eq!(gate(&store, cx), Gate::Setup);
    let outcome = fugue_hostlink::SetupOutcome { status: status("unlocked"), key: fugue_hostlink::RecoveryKey::for_test("AAAA-BBBB-CCCC") };
    apply(&store, VaultUpdate::SetupDone(Ok(outcome)), cx);
    assert_eq!(gate(&store, cx), Gate::RecoveryKey);
    cx.update(|cx| assert_eq!(store.read(cx).recovery_key(), Some("AAAA-BBBB-CCCC")));
    assert_eq!(events.borrow().as_slice(), [VaultEvent::Settled { op: Op::Setup, ok: true }]);
    cx.update(|cx| store.update(cx, |s, cx| s.close_recovery_key(cx)));
    cx.update(|cx| assert_eq!(store.read(cx).recovery_key(), None));
    assert_eq!(gate(&store, cx), Gate::Open);
}

#[gpui::test]
fn a_failed_setup_holds_no_key_and_reports_failure(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    apply(&store, VaultUpdate::Status(Ok(status("not_configured"))), cx);
    apply(&store, VaultUpdate::SetupDone(Err(VaultFailure::code("invalid_argument"))), cx);
    cx.update(|cx| assert_eq!(store.read(cx).recovery_key(), None));
    assert_eq!(gate(&store, cx), Gate::Setup);
    assert_eq!(events.borrow().as_slice(), [VaultEvent::Settled { op: Op::Setup, ok: false }]);
}

#[gpui::test]
fn unlocking_moves_locked_to_unlocked_and_a_failure_stays_locked(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    apply(&store, VaultUpdate::Status(Ok(status("locked"))), cx);
    cx.update(|cx| store.update(cx, |s, cx| assert!(!s.unlock(SecretText::new("a fake passphrase".into()), cx), "no link behind it")));
    cx.update(|cx| assert_eq!(store.read(cx).state().failure_of(&[Op::Unlock]), Some("The host is not reachable. Try again.")));
    apply(&store, VaultUpdate::Unlocked { recovery: false, result: Err(VaultFailure::code("vault.invalid_passphrase")) }, cx);
    assert_eq!(gate(&store, cx), Gate::Unlock);
    apply(&store, VaultUpdate::Unlocked { recovery: true, result: Ok(status("unlocked")) }, cx);
    assert_eq!(gate(&store, cx), Gate::Open);
    assert_eq!(
        events.borrow().as_slice(),
        [VaultEvent::Settled { op: Op::Unlock, ok: false }, VaultEvent::Settled { op: Op::UnlockWithRecovery, ok: true }]
    );
}

#[gpui::test]
fn a_topic_signal_re_read_closes_the_app_again_and_lock_does_too(cx: &mut TestAppContext) {
    let (store, events) = watch(cx);
    apply(&store, VaultUpdate::Status(Ok(status("unlocked"))), cx);
    apply(&store, VaultUpdate::Status(Ok(status("locked"))), cx);
    assert_eq!(gate(&store, cx), Gate::Unlock, "another window locked it");
    apply(&store, VaultUpdate::Status(Ok(status("unlocked"))), cx);
    apply(&store, VaultUpdate::Locked(Ok(status("locked"))), cx);
    assert_eq!(gate(&store, cx), Gate::Unlock);
    assert_eq!(events.borrow().as_slice(), [VaultEvent::Settled { op: Op::Lock, ok: true }]);
}

#[gpui::test]
fn secrets_are_written_only_while_unlocked_and_the_value_is_dropped_otherwise(cx: &mut TestAppContext) {
    let (store, _) = watch(cx);
    let secret = || NewSecret {
        scope: SecretScope::Global,
        scope_id: String::new(),
        name: "API_TOKEN".into(),
        description: String::new(),
        value: SecretText::new("a fake value".into()),
    };
    apply(&store, VaultUpdate::Status(Ok(status("locked"))), cx);
    cx.update(|cx| store.update(cx, |s, cx| assert!(!s.put_secret(secret(), cx))));
    cx.update(|cx| assert!(!store.update(cx, |s, cx| s.delete_secret("s1", cx))));
    cx.update(|cx| assert_eq!(store.read(cx).state().busy, None));
    apply(&store, VaultUpdate::Status(Ok(status("unlocked"))), cx);
    cx.update(|cx| assert_eq!(store.read(cx).state().phase, Phase::Unlocked));
    apply(&store, VaultUpdate::SecretPut(Err(VaultFailure::code("secrets.invalid_name"))), cx);
    cx.update(|cx| assert_eq!(store.read(cx).state().failure_of(&[Op::PutSecret]), Some("The host does not accept this name.")));
}
