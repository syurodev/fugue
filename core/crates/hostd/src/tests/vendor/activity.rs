//! What moves the time of a session's last activity, and what of the host's own does not.

use super::faults::run_sql;
use super::send_now::end_of;
use super::*;

/// The vault's lock and unlock are written to the session and are no activity of it.
#[tokio::test(flavor = "multi_thread")]
async fn the_vaults_lock_and_unlock_are_no_activity() {
    let host = Host::start().await;
    let session = host.session().await;
    let stored = || async { host.transcripts.records().snapshot(&session).await.unwrap() };
    let before = stored().await;
    host.data.vault.lock();
    host.until(&session, |event| event.metadata.state == "waiting").await;
    assert_eq!(stored().await.updated_at, before.updated_at, "locked");
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    let locked = stored().await.last_sequence;
    host.until(&session, |event| event.sequence >= locked && event.metadata.state == "ready").await;
    assert_eq!(stored().await.updated_at, before.updated_at, "unlocked");
    host.stop().await;
}

/// The host's own stop and next start move no time of a session that had no turn running.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_and_a_start_of_the_host_are_no_activity() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.vendor.emit(completed("turn-1"));
    host.until(&session, end_of("turn-1")).await;
    let before = host.transcripts.records().snapshot(&session).await.unwrap();
    host.service.close(Duration::from_secs(10)).await;
    let stored = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!((stored.state.as_str(), &stored.updated_at), ("closed", &before.updated_at));
    let host = host.restart().await;
    assert_eq!(host.transcripts.records().snapshot(&session).await.unwrap().updated_at, before.updated_at);
    host.stop().await;
}

/// A turn that the stop cuts off is the session's: its end dates the session.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_the_stop_of_the_host_cuts_off_is_activity() {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    host.service.close(Duration::from_secs(10)).await;
    let closed = host.journal(&session).await.into_iter().find(of("VendorSessionClosed")).unwrap();
    assert_eq!(host.transcripts.records().snapshot(&session).await.unwrap().updated_at, closed.recorded_at);
    host.stop().await;
}

/// A close that the stop of the host could not write is a failure of the session, and dates it.
#[tokio::test(flavor = "multi_thread")]
async fn a_failure_inside_the_stop_of_the_host_is_activity() {
    let host = Host::start().await;
    let session = host.session().await;
    let before = host.transcripts.records().snapshot(&session).await.unwrap().updated_at;
    // Only the close of the host's stop cannot be written; what says the failure can.
    let trigger = "CREATE TEMP TRIGGER unclosable BEFORE UPDATE OF close_reason ON vendor_sessions
                   WHEN NEW.close_reason='host_stop' BEGIN SELECT RAISE(ABORT, 'arranged'); END";
    run_sql(&host, trigger.to_owned()).await;
    host.service.close(Duration::from_secs(10)).await;
    let stored = host.transcripts.records().snapshot(&session).await.unwrap();
    assert_eq!(stored.close_reason, "actor_failure");
    assert!(stored.updated_at > before);
    host.stop().await;
}
