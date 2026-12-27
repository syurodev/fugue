//! The wait for a card of a memory write: what a grant covers, every way the wait ends and that
//! an answer frees its own card alone.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::Error;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::ErrorCode;
use fugue_transcript::Redactor;
use fugue_vault::Vault;
use futures::future::{BoxFuture, FutureExt};
use serde_json::json;
use tokio::sync::Notify;

use super::approvals::open_at;
use super::session_memory::{add, text_of, update, Call, Rig, DENIED, WITHDRAWN, WRITE};
use super::session_tools::{started, Served, OTHER_PID, PID};
use super::*;
use crate::services::sessiontools::{Ports, SessionTools, CARD_LIFETIME};
use crate::state::HostState;

#[tokio::test(flavor = "multi_thread")]
async fn an_allow_once_is_for_that_call_and_that_content_alone() {
    let rig = Rig::asking().await;
    let one = add("one");
    let mut call = rig.write(&one);
    let ticket = rig.card(&mut call).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    assert!(!call.await.unwrap().is_error);
    // The approval was claimed, which uses it up.
    assert!(rig.served.approvals.owner().lookup(&ticket.request_id).is_none());
    // The same words again and other words: each is asked.
    for label in ["two", "three"] {
        assert_eq!(text_of(&rig.asked(&add(label), "denied").await), (DENIED, true));
    }
    assert_eq!(rig.labels().await, ["one"]);
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_grant_covers_the_memory_writes_of_that_run_alone() {
    let rig = Rig::asking().await;
    // The fake's sessions share their output: the first one's is held, so that it stays running.
    let _first_output = rig.host.vendor.output.lock().unwrap().take();
    let (other, other_token) = started(&rig.host, "start-2", OTHER_PID).await;
    let one = add("one");
    let mut call = rig.write(&one);
    let ticket = rig.card(&mut call).await;
    // The grant is recorded under the run, so that no other one can ever use it.
    let scope = &ticket.request.binding.grant_scope_key;
    assert!(scope.starts_with(&format!("{WRITE}/run-")), "{scope}");
    rig.answer(&ticket, "allowed_session").await.unwrap();
    assert!(!call.await.unwrap().is_error);
    // Every write of the three kinds, without a card.
    assert!(!rig.run(&add("two")).await.is_error);
    let entry = rig.entries().await.into_iter().find(|entry| entry.label == "two").unwrap();
    assert!(!rig.run(&update(&entry, "changed")).await.is_error);
    let take = json!({"op": "invalidate", "id": entry.id, "revision": entry.revision + 1, "reason": "wrong"});
    assert!(!rig.run(&take).await.is_error);

    // Another session is asked.
    rig.served.attach(2, &other_token, Some(OTHER_PID)).await.unwrap();
    let records = rig.host.transcripts.records();
    records.update_policy(&other, records.snapshot(&other).await.unwrap().policy_revision, "ask").await.unwrap();
    let theirs = add("theirs");
    let ctx = rig.served.connection(2, Some(OTHER_PID));
    let request = pb::CallToolRequest { name: WRITE.to_owned(), arguments: theirs.to_string().into_bytes(), ..Default::default() };
    let mut call: Call<'_> = Box::pin(rig.served.tools.call_tool(ctx, request));
    rig.card_for(&mut call, &other).await;
    drop(call);

    // And the same run after the vault was locked.
    rig.host.data.vault.lock();
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert_eq!(text_of(&rig.asked(&add("after the lock"), "denied").await), (DENIED, true));
    assert_eq!(rig.labels().await, ["one", "two"]);
    rig.stop().await;
}

/// How a wait is ended by the host.
#[derive(Debug, Clone, Copy)]
enum End {
    Revoked,
    Closed,
    Locked,
    ShutDown,
}

#[tokio::test(flavor = "multi_thread")]
async fn each_end_of_the_wait_closes_the_card_and_writes_nothing() {
    for end in [End::Revoked, End::Closed, End::Locked, End::ShutDown] {
        let rig = Rig::asking().await;
        let arguments = add("late");
        let mut call = rig.write(&arguments);
        let ticket = rig.card(&mut call).await;
        match end {
            End::Revoked => rig.host.service.tokens().revoke_session(&rig.session),
            End::Closed => drop(rig.host.service.close_command("close-1", &rig.session).await.unwrap()),
            End::Locked => rig.host.data.vault.lock(),
            End::ShutDown => rig.served.approvals.shutdown(),
        }
        let answer = rig.uncarded(call).await;
        match end {
            End::Revoked | End::Closed => assert_eq!(answer.unwrap_err().message(), "the session token is no longer valid", "{end:?}"),
            End::Locked => assert_eq!(answer.unwrap_err().code(), ErrorCode::FailedPrecondition),
            End::ShutDown => assert_eq!(text_of(&answer.unwrap()), (WITHDRAWN, true)),
        }
        if let End::Locked = end {
            rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
        }
        rig.ended(&ticket).await;
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_is_dropped_takes_its_card_with_it() {
    let rig = Rig::asking().await;
    let arguments = add("gone");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    drop(call);
    rig.ended(&ticket).await;
    // Also one whose card was answered and whose answer it had not seen: nothing of it stays.
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.answer(&ticket, "allowed_once").await.unwrap();
    drop(call);
    rig.ended(&ticket).await;
    rig.stop().await;
}

/// The answer and the end are both there when the call looks: the end wins.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_that_an_end_overtakes_writes_nothing() {
    for lock in [false, true] {
        let rig = Rig::asking().await;
        let arguments = add("overtaken");
        let mut call = rig.write(&arguments);
        let ticket = rig.card(&mut call).await;
        rig.answer(&ticket, "allowed_once").await.unwrap();
        if lock {
            rig.host.data.vault.lock();
        } else {
            rig.host.service.tokens().revoke_session(&rig.session);
        }
        let refused = rig.uncarded(call).await.unwrap_err().code();
        assert_eq!(refused, if lock { ErrorCode::FailedPrecondition } else { ErrorCode::PermissionDenied });
        if lock {
            rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
        }
        assert!(rig.labels().await.is_empty());
        rig.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_workspace_voids_an_allow_not_yet_used_and_the_grant() {
    let rig = Rig::asking().await;
    let arguments = add("configured away");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    rig.answer(&ticket, "allowed_session").await.unwrap();
    rig.served.approvals.invalidate_workspace(&rig.host.data.workspace);
    assert_eq!(text_of(&rig.uncarded(call).await.unwrap()), (WITHDRAWN, true));
    // No grant of it is left either.
    assert_eq!(text_of(&rig.asked(&add("next"), "denied").await), (DENIED, true));
    assert!(rig.labels().await.is_empty());
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_expires_and_a_later_answer_writes_nothing() {
    let host = Host::start().await;
    let clock = Arc::new(FakeClock::new(SystemClock.now()));
    let logger = HostLogger::open(&host.data.dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Info).unwrap();
    let secrets =
        SecretStore::new(Arc::clone(&host.data.store), host.data.vault.clone(), Arc::new(SystemClock), Arc::new(Sequence::new("read")));
    let mask = Arc::new(Protected::new(secrets));
    let approvals = open_at(&host.data, &host.hub, &Arc::new(logger), mask, Arc::clone(&clock) as Arc<dyn Clock>);
    let served = Served::with(&host, HostState::for_test(fugue_rpc::ShutdownHandle::new().0), approvals);
    let rig = Rig::over(host, served).await;
    rig.mode("ask").await;
    let arguments = add("expired");
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    assert_eq!(ticket.request.expires_at, Some(clock.now() + CARD_LIFETIME));
    assert_eq!(CARD_LIFETIME, Duration::from_secs(1800));
    clock.advance(CARD_LIFETIME - Duration::from_secs(1));
    rig.served.approvals.owner().expire_due();
    assert!(futures::poll!(call.as_mut()).is_pending() && rig.cards().len() == 1);
    clock.advance(Duration::from_secs(1));
    rig.served.approvals.owner().expire_due();
    assert_eq!(text_of(&call.await.unwrap()), ("the approval expired before the user answered", true));
    rig.ended(&ticket).await;

    // Allowed in time and used too late: the approval can no longer be claimed.
    let mut call = rig.write(&arguments);
    let ticket = rig.card(&mut call).await;
    clock.advance(CARD_LIFETIME - Duration::from_secs(1));
    rig.answer(&ticket, "allowed_once").await.unwrap();
    clock.advance(Duration::from_secs(2));
    let refused = call.await.unwrap_err();
    assert_eq!((refused.code(), refused.message()), (ErrorCode::FailedPrecondition, "the approval could not be used for this call"));
    assert!(rig.labels().await.is_empty());
    rig.stop().await;
}

/// The protected values could not be read.
struct Unready;

impl Redactor for Unready {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

impl Masker for Unready {
    fn generation(&self) -> u64 {
        0
    }

    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        async { Err(Error::new(fugue_platform::errcode::Code::Unavailable, "no values")) }.boxed()
    }
}

/// The tools of the host of `rig` over `mask`.
async fn tools_over(rig: &Rig, mask: Arc<dyn Masker>) -> Arc<SessionTools> {
    let data = &rig.host.data;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records =
        VendorStore::new(Arc::clone(&data.store), data.vault.clone(), Arc::clone(&clock), Arc::new(OsRandom), Config::default()).unwrap();
    let logger = HostLogger::open(&data.dir.join("data"), fugue_rpc::current_euid().unwrap(), LogLevel::Info).unwrap();
    let ports = TranscriptPorts {
        store: records,
        vault: data.vault.clone(),
        mask,
        clock,
        hub: EventHub::new("own mask".to_owned()),
        logger: Arc::new(logger),
    };
    Arc::new(SessionTools::new(Ports {
        state: Arc::clone(&rig.served.state),
        vault: data.vault.clone(),
        vendors: Arc::clone(&rig.host.service),
        transcripts: Transcripts::open(ports).await.unwrap(),
        approvals: Arc::clone(&rig.served.approvals),
        memory: rig.memory.clone(),
        store: Arc::clone(&data.store),
        logger: Arc::clone(&rig.host.logger),
    }))
}

/// A result that cannot be masked is refused, and never answered empty as if the tool said nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_that_cannot_be_masked_is_refused() {
    let rig = Rig::open().await;
    let tools = tools_over(&rig, Arc::new(Unready)).await;
    let request = pb::CallToolRequest { name: "fugue_memory_overview".to_owned(), ..Default::default() };
    let refused = tools.call_tool(rig.served.connection(1, Some(PID)), request).await.unwrap_err();
    assert_eq!((refused.code(), refused.message()), (ErrorCode::Unavailable, "the result could not be released"));
    rig.stop().await;
}

/// Once armed, the vault locks while the protected values are waited for.
struct LocksWhenAsked {
    vault: Vault,
    armed: AtomicBool,
    /// Told of each wait that found it unarmed.
    asked: Notify,
}

impl Redactor for LocksWhenAsked {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

impl Masker for LocksWhenAsked {
    fn generation(&self) -> u64 {
        0
    }

    fn ready(&self) -> BoxFuture<'_, Result<(), Error>> {
        match self.armed.swap(false, Ordering::SeqCst) {
            true => self.vault.lock(),
            false => self.asked.notify_one(),
        }
        async { Ok(()) }.boxed()
    }
}

/// A search that was let in before a lock keeps no index of what it read under the lock.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_that_a_lock_overtakes_keeps_no_index() {
    let rig = Rig::open().await;
    let vault = rig.host.data.vault.clone();
    let mask = Arc::new(LocksWhenAsked { vault, armed: AtomicBool::new(false), asked: Notify::new() });
    let tools = tools_over(&rig, Arc::clone(&mask) as _).await;
    // The transcripts wait for the values once as they open; the next wait is the search's.
    mask.asked.notified().await;
    mask.armed.store(true, Ordering::SeqCst);
    let request =
        pb::CallToolRequest { name: "fugue_memory_search".to_owned(), arguments: br#"{"query":"gateway"}"#.to_vec(), ..Default::default() };
    let refused = tools.call_tool(rig.served.connection(1, Some(PID)), request).await.unwrap_err();
    assert_eq!(refused.code(), ErrorCode::FailedPrecondition);
    assert!(!mask.armed.load(Ordering::SeqCst), "nothing waited for the values");
    assert_eq!(tools.kept.count(), 0);
    rig.host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    rig.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_frees_its_own_card_alone_and_a_session_holds_one() {
    let rig = Rig::asking().await;
    let _first_output = rig.host.vendor.output.lock().unwrap().take();
    let (other, other_token) = started(&rig.host, "start-2", OTHER_PID).await;
    rig.served.attach(2, &other_token, Some(OTHER_PID)).await.unwrap();
    let records = rig.host.transcripts.records();
    records.update_policy(&other, records.snapshot(&other).await.unwrap().policy_revision, "ask").await.unwrap();
    let mine = add("mine");
    let mut first = rig.write(&mine);
    let waiting = rig.card(&mut first).await;
    // One card at a time for a session.
    let refused = rig.uncarded(rig.write(&add("more"))).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.message()),
        (ErrorCode::FailedPrecondition, "session already has a pending native interaction request")
    );
    let ctx = rig.served.connection(2, Some(OTHER_PID));
    let request = pb::CallToolRequest { name: WRITE.to_owned(), arguments: add("theirs").to_string().into_bytes(), ..Default::default() };
    let mut second: Call<'_> = Box::pin(rig.served.tools.call_tool(ctx, request));
    let theirs = rig.card_for(&mut second, &other).await;
    rig.answer(&theirs, "allowed_session").await.unwrap();
    assert!(!second.await.unwrap().is_error);
    assert!(futures::poll!(first.as_mut()).is_pending(), "another card's answer freed this call");
    assert_eq!(rig.cards().iter().map(|t| &t.request_id).collect::<Vec<_>>(), [&waiting.request_id]);
    assert_eq!(rig.labels().await, ["theirs"]);
    drop(first);
    rig.stop().await;
}
