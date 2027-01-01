//! The end of a run's token: before anything that takes time, with every connection it opened, and
//! also when a close was asked while the vendor still started.

use std::sync::{Mutex, OnceLock};
use std::task::Poll;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_process::{Reason, StopProof, StopStatus};
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{ConnectionId, ErrorCode};

use super::session_tools::*;
use super::*;
use crate::services::sessiontools::SessionTokens;
use crate::state::ClientKind;

/// The token is gone and attaches nothing, while the stop that `host.vendor.close_gate` holds is
/// still under way.
async fn assert_dead_during_the_stop(host: &Host, token: &Secret<String>) {
    host.vendor.close_gate.entered.notified().await;
    assert_eq!(host.service.tokens().verify(token), None, "the token outlived the start of the stop");
    assert!(Served::over(host).attach(1, token, Some(PID)).await.is_err());
    host.vendor.close_gate.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_actor_revokes_before_it_stops_the_vendor() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    host.vendor.close_gate.hold();
    host.vendor.send_panics.store(true, Ordering::SeqCst);
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let send = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "x".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    assert_dead_during_the_stop(&host, &token).await;
    assert!(send.await.unwrap().is_err());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exited_vendor_loses_its_token_before_the_rest_of_its_tree_is_stopped() {
    let host = Host::start().await;
    let (_, token) = started(&host, "start-1", PID).await;
    host.vendor.close_gate.hold();
    host.vendor.crash();
    assert_dead_during_the_stop(&host, &token).await;
    host.stop().await;
}

#[tokio::test]
async fn a_delivery_past_its_limit_revokes_before_it_stops_the_vendor() {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let frozen = freeze_time();
    host.vendor.send_gate.hold();
    host.vendor.close_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let send = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "x".to_owned(), attachments: Vec::new(), files: Vec::new() };
        service.send_command("send-1", message).await
    });
    host.vendor.send_gate.entered.notified().await;
    assert!(host.service.tokens().verify(&token).is_some());
    tokio::time::advance(deliver::DELIVERY_LIMIT + Duration::from_millis(2)).await;
    assert_dead_during_the_stop(&host, &token).await;
    let _ = send.await.unwrap();
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_is_snapshotted_at_its_end_with_the_token_dead_and_the_vendor_stopped() {
    for exits in [false, true] {
        let host = Host::start().await;
        let (session, token) = started(&host, "start-1", PID).await;
        host.send("send-1", &session, "x").await.unwrap();
        host.snapshots.end_gate.hold();
        let close = if exits {
            host.vendor.crash();
            None
        } else {
            let (service, id) = (Arc::clone(&host.service), session.clone());
            Some(tokio::spawn(async move { service.close_command("close-1", &id).await }))
        };
        host.snapshots.end_gate.entered.notified().await;
        assert_eq!(host.service.tokens().verify(&token), None, "exits={exits}");
        assert_eq!(host.vendor.closes.load(Ordering::SeqCst), 1, "snapshotted while the vendor runs: exits={exits}");
        host.snapshots.end_gate.release();
        if let Some(close) = close {
            assert!(close.await.unwrap().unwrap());
        }
        host.until(&session, of("VendorSessionClosed")).await;
        host.stop().await;
    }
}

/// It proves that the hook is called once; a close kills the token long before.
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_is_told_to_the_end_hook_once() {
    let host = Host::start().await;
    let (session, _token) = started(&host, "start-1", PID).await;
    let ended = Arc::new(Mutex::new(Vec::new()));
    let (seen, tokens) = (Arc::clone(&ended), Arc::clone(host.service.tokens()));
    let hook = move |id: &str| seen.lock().unwrap().push((id.to_owned(), tokens.run_of(id)));
    assert!(host.service.on_end.set(Box::new(hook)).is_ok());
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert_eq!(*ended.lock().unwrap(), [(session, None)]);
    host.stop().await;
}

/// Two running sessions, of the peers `PID` and `OTHER_PID`, with the output of the first held.
async fn two(host: &Host) -> ([String; 2], [Secret<String>; 2], tokio::sync::mpsc::UnboundedSender<fugue_vendor_contract::Observation>) {
    let (first, first_token) = started(host, "start-1", PID).await;
    // The fake's sessions share their output: the first one's is held, so that it stays running.
    let output = host.vendor.output.lock().unwrap().take().unwrap();
    let (second, second_token) = started(host, "start-2", OTHER_PID).await;
    ([first, second], [first_token, second_token], output)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_holds_only_so_many_attached_connections() {
    let host = Host::start().await;
    let (_, [token, other], _output) = two(&host).await;
    let served = Served::over(&host);
    // Its eight heavy commands and as many for its bridges.
    for conn in 1..=16 {
        served.attach(conn, &token, Some(PID)).await.unwrap();
    }
    let refused = served.attach(17, &token, Some(PID)).await.unwrap_err();
    assert_eq!((refused.code(), refused.message()), (ErrorCode::FailedPrecondition, "this session has too many attached connections"));
    // Another session has its own count, and a closed connection frees its place.
    served.attach(18, &other, Some(OTHER_PID)).await.unwrap();
    served.state.release_conn(ConnectionId(1));
    served.attach(19, &token, Some(PID)).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_run_ends_its_attached_connections_and_no_other() {
    let host = Host::start().await;
    // Only the newer session is closed: the fake's close ends the shared output.
    let ([_, session], [other, token], _output) = two(&host).await;
    let served = Served::over(&host);
    let [mut attached, mut others, mut silent] = [1, 2, 3].map(|conn| served.state.session_ended(ConnectionId(conn)));
    served.attach(1, &token, Some(OTHER_PID)).await.unwrap();
    served.attach(2, &other, Some(PID)).await.unwrap();
    served.state.open_conn(ConnectionId(3));
    assert!(futures::poll!(&mut attached).is_pending(), "ended while its run goes on");
    host.service.close_command("close-1", &session).await.unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(10), attached).await.is_ok(), "the connection was not ended");
    assert!(futures::poll!(&mut others).is_pending(), "another session's was ended");
    assert!(futures::poll!(&mut silent).is_pending(), "one that attached nothing was ended");
    host.stop().await;
}

fn target() -> ops::Target {
    ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() }
}

fn resume(host: &Host, command: &'static str, session: &str) -> tokio::task::JoinHandle<Result<view::View, failure::Failed>> {
    let (service, id) = (Arc::clone(&host.service), session.to_owned());
    tokio::spawn(async move { service.resume_command(command, &id, target()).await })
}

/// A session with a handle to resume, closed; or, after a crash of the host, `detached`. The
/// old vendor of a crash is returned and held: its output ending would let the dead host's actor
/// go on writing.
pub(super) async fn stopped_session(parts: Parts, detached: bool) -> (Host, String, Option<Arc<Vendor>>) {
    let host = Host::with(parts).await;
    let (session, _) = started(&host, "start-1", PID).await;
    host.report_handle(&session).await;
    if detached {
        let (next, old) = host.crashed().await;
        assert_eq!(next.state(&session).await, "detached");
        return (next, session, Some(old));
    }
    host.service.close_command("close-1", &session).await.unwrap();
    (host, session, None)
}

async fn waits_for(what: &str, ready: impl Fn() -> bool) {
    let polled = async {
        while !ready() {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(10), polled).await.is_ok(), "{what}");
}

/// The session is closed or detached and a resume of it is under way: there is no actor to ask.
#[tokio::test(flavor = "multi_thread")]
async fn a_close_while_a_resume_starts_is_honoured() {
    for (detached, no_bridge) in [(false, false), (true, false), (false, true)] {
        let case = format!("detached={detached} no_bridge={no_bridge}");
        let (host, session, _dead) = stopped_session(Parts { no_bridge, ..Parts::default() }, detached).await;
        let pinned = host.snapshots.calls();
        host.vendor.start_gate.hold();
        let resuming = resume(&host, "resume-1", &session);
        host.vendor.start_gate.entered.notified().await;
        let token = spec(&host).session_token;
        assert_eq!(host.service.tokens().verify(&token).is_some(), !no_bridge, "{case}");
        host.service.close_command("close-2", &session).await.unwrap();
        assert_eq!(host.service.tokens().verify(&token), None, "{case}");
        let closes = host.vendor.closes.load(Ordering::SeqCst);
        host.vendor.start_gate.release();
        let Err(refused) = resuming.await.unwrap() else { panic!("the resume went through a close: {case}") };
        assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::CLOSED_WHILE_STARTING), "{case}");
        assert!(host.service.live(&session).is_none(), "{case}");
        assert_eq!(host.vendor.closes.load(Ordering::SeqCst), closes + 1, "the new process was not stopped");
        assert_eq!(host.state(&session).await, "closed", "{case}");
        assert!(host.service.registry().resuming.is_empty(), "{case}");
        assert_eq!(host.snapshots.calls(), pinned, "a refused resume holds a snapshot: {case}");
        // Nothing of the refused start is left in the way of the next one.
        assert!(resume(&host, "resume-2", &session).await.unwrap().is_ok(), "{case} log={}", host.log());
        host.stop().await;
    }
}

/// The resume is asked, by itself or for a message, and has not minted its token yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_close_before_the_resume_minted_its_token_is_honoured() {
    for (detached, by_send) in [(false, false), (true, false), (false, true)] {
        let case = format!("detached={detached} by_send={by_send}");
        let (host, session, _dead) = stopped_session(Parts::default(), detached).await;
        let (spawned, pinned) = (host.vendor.specs.lock().unwrap().len(), host.snapshots.calls());
        let held = host.service.reserving.lock().await;
        let asked = if by_send {
            let (service, id) = (Arc::clone(&host.service), session.clone());
            tokio::spawn(async move {
                let message = ops::Message { session_id: id, text: "x".to_owned(), attachments: Vec::new(), files: Vec::new() };
                service.send_command("send-1", message).await
            })
        } else {
            let resuming = resume(&host, "resume-1", &session);
            tokio::spawn(async move { resuming.await.unwrap().map(drop) })
        };
        waits_for("no resume was noted", || host.service.registry().resuming.contains_key(&session)).await;
        host.service.close_command("close-2", &session).await.unwrap();
        drop(held);
        let refused = asked.await.unwrap().unwrap_err();
        assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::CLOSED_WHILE_STARTING), "{case}");
        assert_eq!(host.vendor.specs.lock().unwrap().len(), spawned, "a vendor was started: {case}");
        assert!(host.service.live(&session).is_none(), "{case}");
        assert_eq!(host.state(&session).await, "closed", "{case}");
        assert!(host.service.registry().resuming.is_empty(), "{case}");
        assert_eq!(host.snapshots.calls(), pinned, "a refused resume holds a snapshot: {case}");
        assert!(resume(&host, "resume-2", &session).await.unwrap().is_ok(), "{case} log={}", host.log());
        host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_resume_whose_stop_is_not_proved_holds_the_session_back() {
    let (host, session, _) = stopped_session(Parts::default(), false).await;
    *host.vendor.pid.lock().unwrap() = fake::UNREAPABLE;
    host.vendor.start_gate.hold();
    let first = resume(&host, "resume-1", &session);
    host.vendor.start_gate.entered.notified().await;
    host.service.close_command("close-2", &session).await.unwrap();
    // A second one, past its first look at the old process when the first ends.
    let held = host.service.reserving.lock().await;
    let read = host.vendor.directories.load(Ordering::SeqCst);
    let second = resume(&host, "resume-2", &session);
    waits_for("the second resume read no directory", || host.vendor.directories.load(Ordering::SeqCst) > read).await;
    let unproved = StopProof { status: StopStatus::Unknown, reason: Reason::GroupNotEmpty };
    *host.vendor.close_proof.lock().unwrap() = Some(unproved);
    let spawned = host.vendor.specs.lock().unwrap().len();
    let mut topic = host.hub.subscribe("vendor-sessions", None).await.unwrap();
    host.vendor.start_gate.release();
    assert!(first.await.unwrap().is_err());
    // No row changes, so the subscribers are told beside the journal.
    let told = loop {
        let event = tokio::time::timeout(Duration::from_secs(30), topic.next()).await.unwrap().unwrap();
        if event.kind == "vendor_session.resume_changed" {
            break String::from_utf8(event.payload.to_vec()).unwrap();
        }
    };
    assert_eq!(told, format!(r#"{{"session_id":"{session}","resumable":false,"resume_block":"stop_unproved"}}"#));
    drop(held);
    let held_back = (Code::VendorSessionState, failure::RESUME_REFUSED_UNPROVED);
    for asked in [second, resume(&host, "resume-3", &session)] {
        let Err(refused) = asked.await.unwrap() else { panic!("a second vendor was started on the conversation") };
        assert_eq!((refused.code, refused.message()), held_back);
    }
    let refused = host.send("send-1", &session, "hello").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), held_back);
    assert_eq!(host.vendor.specs.lock().unwrap().len(), spawned);
    let listed = host.service.list().await.unwrap().0;
    assert!(listed.iter().any(|view| view.session_id == session && !view.resumable && view.resume_block == "stop_unproved"));

    // With only its leader confirmed gone, the user alone goes on, and the install ends the doubt.
    host.service.registry().refused.insert(session.clone(), recover::Doubt::LeaderGone);
    let refused = host.send("send-2", &session, "hello").await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::RESUME_REQUIRED));
    *host.vendor.pid.lock().unwrap() = PID;
    *host.vendor.close_proof.lock().unwrap() = None;
    resume(&host, "resume-4", &session).await.unwrap().unwrap();
    assert!(host.service.registry().refused.is_empty());
    host.stop().await;
}

#[tokio::test]
async fn another_sessions_spawn_does_not_hold_up_an_attach() {
    let host = Host::start().await;
    let (_, token) = started(&host, "start-1", PID).await;
    let _first_output = host.vendor.output.lock().unwrap().take();
    host.vendor.spawn_gate.hold();
    let start = {
        let (service, target) = (Arc::clone(&host.service), host.target());
        tokio::spawn(async move { service.start_command("start-2", "claude", target).await })
    };
    host.vendor.spawn_gate.entered.notified().await;
    let served = Served::over(&host);
    // A check that waits for the spawn runs out of its time at once under a paused clock.
    tokio::time::pause();
    let attached = served.attach(1, &token, Some(PID)).await;
    tokio::time::resume();
    assert!(attached.is_ok(), "refused while another session was being spawned: {attached:?}");
    host.vendor.spawn_gate.release();
    start.await.unwrap().unwrap();
    host.stop().await;
}

/// A scan would wait for the spawn that is held: the refusal comes without one.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_cannot_attach_is_refused_before_its_peer_is_looked_for() {
    let host = Host::start().await;
    *host.vendor.pid.lock().unwrap() = PID;
    host.vendor.spawn_gate.hold();
    let start = starting(&host);
    host.vendor.spawn_gate.entered.notified().await;
    let served = Served::over(&host);
    served.state.open_conn(ConnectionId(1));
    served.state.begin_hello(ConnectionId(1)).unwrap();
    served.state.lease_hello(ConnectionId(1), ClientKind::App).unwrap();
    let request = pb::AttachRequest { session_token: spec(&host).session_token.reveal().clone(), ..Default::default() };
    let attach = Box::pin(served.tools.attach(served.connection(1, Some(PID)), request));
    let Poll::Ready(Err(refused)) = futures::poll!(attach) else { panic!("the peer was looked for first") };
    assert_eq!(refused.code(), ErrorCode::PermissionDenied);
    host.vendor.spawn_gate.release();
    start.await.unwrap().unwrap();
    host.stop().await;
}

/// Notes, at each end it is told of, whether the token still works.
#[derive(Default)]
struct Watching {
    token: OnceLock<(Arc<SessionTokens>, Secret<String>)>,
    alive: Mutex<Vec<bool>>,
}

impl Watching {
    fn look(&self) {
        if let Some((tokens, token)) = self.token.get() {
            self.alive.lock().unwrap().push(tokens.verify(token).is_some());
        }
    }
}

impl RequestRelay for Watching {
    fn relay(&self, _asking: Asking) {}
    fn cancel_request(&self, _session_id: &str, _request_id: &str) {}
    fn cancel_turn(&self, _session_id: &str, _turn_id: &str) {}
    fn withdraw_turn(&self, _session_id: &str, _turn_id: &str) {}
    fn end_session(&self, _session_id: &str) {
        self.look();
    }
    fn shutdown(&self) {
        self.look();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopping_host_revokes_before_the_relay_shuts_down() {
    let relay = Arc::new(Watching::default());
    let host = Host::with(Parts { relay: Some(Arc::clone(&relay) as _), ..Parts::default() }).await;
    let (_, token) = started(&host, "start-1", PID).await;
    assert!(relay.token.set((Arc::clone(host.service.tokens()), token)).is_ok());
    host.service.close(Duration::from_secs(10)).await;
    let alive = relay.alive.lock().unwrap().clone();
    assert!(!alive.is_empty() && !alive.contains(&true), "{alive:?}");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_bridge_a_start_hands_over_neither_token_nor_bridge() {
    let host = Host::with(Parts { no_bridge: true, ..Parts::default() }).await;
    let (_, token) = started(&host, "start-1", PID).await;
    assert_eq!(token.reveal(), "");
    let spec = spec(&host);
    assert_eq!((spec.bridge_binary.as_str(), spec.bridge_socket.as_str()), ("", ""));
    host.stop().await;
}
