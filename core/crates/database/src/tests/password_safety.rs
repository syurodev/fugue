//! Regression tests for pending URL password expiry and stale `provide_secret` calls (FUG-731).

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Waker};
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{code, draft, draft_of, secret, Fixture, CANARY};
use crate::memory::{Slot, PENDING_TTL};
use crate::{Auth, Draft, SaveInput, SaveMode, Secrets};

fn url() -> String {
    format!("postgres://app:{CANARY}@db.example/shop")
}

async fn password_of(f: &Fixture, id: &str) -> Option<Vec<u8>> {
    let (c, _) = f.db.load(id, "").await.unwrap();
    f.db.secret(&c, Slot::Password).await.unwrap().map(|value| value.to_vec())
}

async fn waits<F: Future>(f: &Fixture, mut future: std::pin::Pin<&mut F>) -> bool {
    for _ in 0..32 {
        let mut context = Context::from_waker(Waker::noop());
        if future.as_mut().poll(&mut context).is_ready() {
            return false;
        }
        if f.db.writes.try_lock().is_err() {
            tokio::task::yield_now().await;
        }
    }
    true
}

#[tokio::test]
async fn update_with_lost_pending_password_refuses_and_changes_nothing() {
    let f = Fixture::new().await;
    let saved = f.save(draft("shop"), "old-pw").await.unwrap();
    assert!(saved.has_password);

    // Expired handle.
    let expired = f.db.parse_url(&url()).await.unwrap().pending_id;
    f.clock.advance(PENDING_TTL + Duration::from_millis(1));
    // Already-used handle.
    let used = f.db.parse_url(&url()).await.unwrap().pending_id;
    let other = f.db.save(SaveInput { draft: draft("other"), pending_id: used.clone(), ..SaveInput::default() }).await.unwrap();
    assert!(other.has_password);

    for (label, handle) in [("expired", expired), ("used", used), ("unknown", "missing-handle".to_owned())] {
        let mut updated = draft_of(&saved);
        updated.settings.comment = format!("edited-{label}");
        let result = f.db.save(SaveInput { draft: updated, pending_id: handle, ..SaveInput::default() }).await;
        assert_eq!(code(result), Code::DatabasePasswordExpired, "{label}");
        let after = f.db.get(&saved.id, "").await.unwrap();
        assert_eq!(after.settings.comment, "", "{label}");
        assert_eq!(after.updated_at, saved.updated_at, "{label}");
        assert_eq!(password_of(&f, &saved.id).await, Some(b"old-pw".to_vec()), "{label}");
    }
}

#[tokio::test]
async fn taken_name_does_not_spend_parsed_password() {
    let f = Fixture::new().await;
    let _existing = f.save(draft("taken"), "existing-pw").await.unwrap();
    let handle = f.db.parse_url(&url()).await.unwrap().pending_id;

    let refused = f.db.save(SaveInput { draft: draft("taken"), pending_id: handle.clone(), ..SaveInput::default() }).await;
    assert_eq!(code(refused), Code::DatabaseNameTaken);

    let created = f.db.save(SaveInput { draft: draft("free"), pending_id: handle, ..SaveInput::default() }).await.unwrap();
    assert!(created.has_password);
    assert_eq!(password_of(&f, &created.id).await, Some(CANARY.into()));
}

#[tokio::test]
async fn url_without_password_auth_none_and_save_without_pending_behave_as_today() {
    let f = Fixture::new().await;

    let no_pw = f.db.parse_url("postgres://app@db.example/shop").await.unwrap();
    assert!(!no_pw.password_present);
    assert!(no_pw.pending_id.is_empty());
    let created = f.db.save(SaveInput { draft: draft("no-url-pw"), pending_id: no_pw.pending_id, ..SaveInput::default() }).await.unwrap();
    assert!(!created.has_password);

    // Updating a saved connection without a pending_id keeps its password.
    let with_pw = f.save(draft("with-pw"), "kept-pw").await.unwrap();
    let mut edited = draft_of(&with_pw);
    edited.settings.comment = "still-kept".to_owned();
    let edited = f.db.save(SaveInput { draft: edited, ..SaveInput::default() }).await.unwrap();
    assert!(edited.has_password);
    assert_eq!(password_of(&f, &with_pw.id).await, Some(b"kept-pw".to_vec()));

    // auth = none ignores pending_id (even expired) and stores no password.
    let expired = f.db.parse_url(&url()).await.unwrap().pending_id;
    f.clock.advance(PENDING_TTL + Duration::from_millis(1));
    let none_plain =
        f.db.save(SaveInput { draft: Draft { auth: Some(Auth::None), ..draft("none-plain") }, ..SaveInput::default() }).await.unwrap();
    let none_expired = f
        .db
        .save(SaveInput { draft: Draft { auth: Some(Auth::None), ..draft("none-expired") }, pending_id: expired, ..SaveInput::default() })
        .await
        .unwrap();
    assert!(!none_plain.has_password);
    assert!(!none_expired.has_password);
}

#[tokio::test]
async fn provide_secret_checks_expected_updated_at_and_holds_neither_on_mismatch() {
    let f = Fixture::new().await;
    let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();

    // Matching timestamp stores both password and key_password.
    let both = Secrets { password: secret("pw-match"), key_password: secret("key-match") };
    f.db.provide_secret(&c.id, "", both, Some(c.updated_at)).await.unwrap();
    assert_eq!(f.db.memory.peek_provided(&c.id, Slot::Password, f.clock.as_ref()).map(|v| v.reveal().clone()), Some(b"pw-match".to_vec()));
    assert_eq!(
        f.db.memory.peek_provided(&c.id, Slot::KeyPassword, f.clock.as_ref()).map(|v| v.reveal().clone()),
        Some(b"key-match".to_vec())
    );

    // A save between ask and provide advances updated_at and drops previously provided secrets.
    f.clock.advance(Duration::from_secs(1));
    let mut moved = draft_of(&c);
    moved.settings.host = "other.example".to_owned();
    let updated = f.db.save(SaveInput { draft: moved, ..SaveInput::default() }).await.unwrap();
    assert_ne!(updated.updated_at, c.updated_at);
    f.host.held.lock().unwrap().clear();

    let stale = Secrets { password: secret("pw-stale"), key_password: secret("key-stale") };
    let refused = f.db.provide_secret(&c.id, "", stale, Some(c.updated_at)).await;
    assert_eq!(code(refused), Code::DatabaseConnectionChanged);
    assert_eq!(f.db.memory.waiting(), 0);
    assert!(f.host.held.lock().unwrap().is_empty());

    // Without expected_updated_at it behaves as today.
    let untagged = Secrets { password: secret("pw-none"), key_password: secret("key-none") };
    f.db.provide_secret(&c.id, "", untagged, None).await.unwrap();
    assert_eq!(f.db.memory.peek_provided(&c.id, Slot::Password, f.clock.as_ref()).map(|v| v.reveal().clone()), Some(b"pw-none".to_vec()));
    assert_eq!(
        f.db.memory.peek_provided(&c.id, Slot::KeyPassword, f.clock.as_ref()).map(|v| v.reveal().clone()),
        Some(b"key-none".to_vec())
    );
}

#[tokio::test]
async fn provide_secret_waits_for_inflight_save_and_refuses_stale_timestamp() {
    let f = Fixture::new().await;
    let c = f.save(Draft { save_mode: Some(SaveMode::Never), ..draft("asked") }, "").await.unwrap();
    let old_updated_at = c.updated_at;

    // Hold the write lock while a save and a provide queue behind it, so the save commits before
    // provide reads the connection under the same lock.
    let held = f.db.writes.lock().await;
    f.clock.advance(Duration::from_secs(1));
    let mut moved = draft_of(&c);
    moved.settings.host = "moved.example".to_owned();
    let saving = f.db.save(SaveInput { draft: moved, ..SaveInput::default() });
    let mut saving = pin!(saving);
    assert!(waits(&f, saving.as_mut()).await);

    let providing =
        f.db.provide_secret(&c.id, "", Secrets { password: secret("pw-race"), key_password: secret("key-race") }, Some(old_updated_at));
    let mut providing = pin!(providing);
    assert!(waits(&f, providing.as_mut()).await);

    f.host.held.lock().unwrap().clear();
    drop(held);
    let (saved, provided) = tokio::join!(saving, providing);
    assert_ne!(saved.unwrap().updated_at, old_updated_at);
    assert_eq!(code(provided), Code::DatabaseConnectionChanged);
    assert_eq!(f.db.memory.waiting(), 0);
    assert!(f.host.held.lock().unwrap().is_empty());
}
