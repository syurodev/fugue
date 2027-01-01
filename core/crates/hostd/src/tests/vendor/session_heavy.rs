//! `AcquireHeavySlot` of an attached session: its turn among the local clients and everything that
//! takes its slot away. The wait and the hold themselves are tested with the slots.

use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::{BoxEventStream, CallContext, ErrorCode, RpcError, RpcResult};
use futures::{poll, FutureExt, StreamExt};

use super::session_tools::*;
use super::*;
use crate::services::heavy::{never_lost, Configured, HeavySlots};
use crate::services::sessiontools::{HEAVY, RUNNING};
use crate::state::ClientKind;

type Answer = BoxEventStream<pb::AcquireHeavySlotResponse>;

struct Rig {
    host: Host,
    served: Served,
    slots: Arc<HeavySlots>,
    session: String,
    token: Secret<String>,
}

/// A started session attached on connection 1, over `commands` slots held without limit.
async fn rig(commands: i64) -> Rig {
    let host = Host::start().await;
    let (session, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    let configured: Configured = Box::new(move || std::future::ready(Ok((commands, 0))).boxed());
    let slots = HeavySlots::new(configured, Arc::clone(&served.state), Arc::clone(&host.logger));
    Rig { host, served, slots, session, token }
}

impl Rig {
    fn ctx(&self) -> CallContext {
        self.served.connection(1, Some(PID))
    }

    async fn ask(&self) -> RpcResult<Answer> {
        self.served.tools.heavy_slot(&self.slots, self.ctx()).await
    }

    /// An answer that is due at once: a slot that is never given back fails the test.
    async fn asked(&self) -> RpcResult<Answer> {
        soon(self.ask()).await
    }

    /// What `fugue exclusive` of the user gets, holding its slot.
    async fn local(&self) -> BoxEventStream<()> {
        soon(self.slots.acquire(&mut never_lost())).await.unwrap().stream((), never_lost())
    }

    /// Lets the tasks of the holders run until `held` slots are taken.
    async fn until_held(&self, held: usize) {
        until("the slots were not given back", || self.slots.held() == held).await;
    }
}

/// What `waited` comes to, which is due at once.
async fn soon<F: std::future::IntoFuture>(waited: F) -> F::Output {
    let done = tokio::time::timeout(Duration::from_secs(30), waited).await;
    assert!(done.is_ok(), "it never came");
    done.unwrap()
}

/// Waits for `done`, which what was asked for brings about shortly.
pub(super) async fn until(what: &str, done: impl Fn() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(30), async {
        while !done() {
            tokio::task::yield_now().await;
        }
    });
    assert!(waited.await.is_ok(), "{what}");
}

fn refused(answer: RpcResult<Answer>) -> RpcError {
    match answer {
        Ok(_) => panic!("a slot was granted"),
        Err(refused) => refused,
    }
}

async fn granted(stream: &mut Answer) {
    assert!(soon(stream.next()).await.unwrap().unwrap().acquired);
    assert!(poll!(stream.next()).is_pending(), "the stream ends by itself");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_and_a_local_client_share_the_slots_and_the_tools_still_answer() {
    let rig = rig(1).await;
    let local = rig.local().await;
    let mut asked = Box::pin(rig.ask());
    assert!(poll!(&mut asked).is_pending(), "the session did not wait for the local client");
    drop(local);
    let mut stream = soon(asked).await.unwrap();
    granted(&mut stream).await;
    // Held for as long as a build runs: no tool call of the run waits for it.
    let binding = rig.served.state.session_binding(fugue_rpc::ConnectionId(1)).unwrap();
    assert_eq!(rig.host.service.tokens().limits(&binding).unwrap().free(), RUNNING);
    let overview = pb::CallToolRequest { name: "fugue_memory_overview".to_owned(), ..Default::default() };
    assert!(!rig.served.tools.call_tool(rig.ctx(), overview).await.unwrap().is_error);
    let mut lost = never_lost();
    let mut next = Box::pin(rig.slots.acquire(&mut lost));
    assert!(poll!(&mut next).is_pending(), "the local client did not wait for the session");
    // The client of the session is gone.
    drop(stream);
    let _next = soon(next).await.unwrap();
    rig.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_attached_session_of_an_unlocked_vault_gets_a_slot() {
    let rig = rig(1).await;
    let stranger = rig.served.connection(2, Some(PID));
    rig.served.state.open_conn(fugue_rpc::ConnectionId(2));
    let asked = soon(rig.served.tools.heavy_slot(&rig.slots, stranger)).await;
    assert_eq!(refused(asked).code(), ErrorCode::PermissionDenied);
    rig.served.state.begin_hello(fugue_rpc::ConnectionId(2)).unwrap();
    rig.served.state.lease_hello(fugue_rpc::ConnectionId(2), ClientKind::Cli).unwrap();
    let asked = soon(rig.served.tools.heavy_slot(&rig.slots, stranger)).await;
    assert_eq!(refused(asked).code(), ErrorCode::PermissionDenied, "a local client passed for a session");
    rig.host.data.vault.lock();
    assert_eq!(refused(rig.asked().await).code(), ErrorCode::FailedPrecondition);
    assert_eq!(rig.slots.held(), 0);
    rig.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_during_the_wait_refuses_the_grant() {
    let rig = rig(1).await;
    let local = rig.local().await;
    let mut asked = Box::pin(rig.ask());
    assert!(poll!(&mut asked).is_pending());
    rig.host.data.vault.lock();
    drop(local);
    let refused = refused(soon(asked).await);
    assert_eq!((refused.code(), refused.message()), (ErrorCode::FailedPrecondition, "the vault is locked"));
    assert_eq!(rig.slots.held(), 0);
    rig.host.stop().await;
}

#[derive(Debug, Clone, Copy)]
enum End {
    /// The user closes the session.
    Closed,
    /// The token alone ends, as when the vendor exits.
    Revoked,
    Host,
    /// No client is left, which a session is not: the host stops all the same.
    Idle,
}

impl Rig {
    async fn end(&self, end: End) {
        match end {
            End::Closed => assert!(self.host.service.close_command("close-1", &self.session).await.unwrap()),
            End::Revoked => self.host.service.tokens().revoke_session(&self.session),
            End::Host => self.served.state.trigger_shutdown(false, "shutdown"),
            End::Idle => assert!(self.served.state.stop_if_unused(&self.served.state.leases()), "the session kept the host"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_session_that_ends_is_refused_and_takes_nothing() {
    for end in [End::Closed, End::Revoked, End::Host, End::Idle] {
        let rig = rig(1).await;
        // Not one of the host's streams: its end must not be what frees the slot.
        let _local = soon(rig.slots.acquire(&mut never_lost())).await.unwrap();
        let mut asked = Box::pin(rig.ask());
        assert!(poll!(&mut asked).is_pending(), "{end:?}");
        rig.end(end).await;
        let refused = refused(soon(asked).await);
        let code = if matches!(end, End::Host | End::Idle) { ErrorCode::Unavailable } else { ErrorCode::PermissionDenied };
        assert_eq!(refused.code(), code, "{end:?}");
        assert_eq!(rig.slots.held(), 1, "{end:?}");
        rig.host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_holding_session_that_ends_gives_its_slot_back() {
    for end in [End::Closed, End::Revoked, End::Host, End::Idle] {
        let rig = rig(1).await;
        let mut stream = rig.asked().await.unwrap();
        granted(&mut stream).await;
        rig.end(end).await;
        // Before the stream is read: a client that does not read holds nothing.
        rig.until_held(0).await;
        assert!(soon(stream.next()).await.is_none(), "{end:?}: the client is not told that its slot is gone");
        rig.host.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_has_only_so_many_heavy_commands_waiting_or_holding() {
    let held = i64::try_from(HEAVY / 2).unwrap();
    let rig = rig(held).await;
    let mut streams = Vec::new();
    for _ in 0..HEAVY / 2 {
        streams.push(rig.asked().await.unwrap());
    }
    let mut waiting: Vec<_> = (HEAVY / 2..HEAVY).map(|_| Box::pin(rig.ask())).collect();
    for asked in &mut waiting {
        assert!(poll!(asked).is_pending());
    }
    let over = refused(rig.asked().await);
    assert_eq!(over.code(), ErrorCode::Unavailable);
    assert_eq!(over.message(), "too many heavy commands of this session are waiting or running");
    // A wait given up and a stream dropped each make room again.
    waiting.pop();
    let mut again = Box::pin(rig.ask());
    assert!(poll!(&mut again).is_pending());
    assert_eq!(refused(rig.asked().await).code(), ErrorCode::Unavailable, "the new wait is not counted");
    streams.pop();
    let _granted = soon(waiting.remove(0)).await.unwrap();
    let binding = rig.served.state.session_binding(fugue_rpc::ConnectionId(1)).unwrap();
    let limits = rig.host.service.tokens().limits(&binding).unwrap();
    until("the dropped stream kept its place", || limits.heavy_held() == HEAVY - 1).await;
    drop((waiting, again, streams));
    rig.host.stop().await;
}

/// Each `fugue exclusive` attaches a connection of its own: all of them leave the bridges room.
#[tokio::test(flavor = "multi_thread")]
async fn heavy_commands_on_connections_of_their_own_leave_the_bridges_room() {
    let rig = rig(1).await;
    let heavy = u64::try_from(HEAVY).unwrap();
    // Connection 1 is the bridge's. The first command holds the slot, the others wait.
    let (mut holding, mut waiting) = (Vec::new(), Vec::new());
    for conn in 2..2 + heavy {
        rig.served.attach(conn, &rig.token, Some(PID)).await.unwrap();
        let ctx = rig.served.connection(conn, Some(PID));
        let mut asked = Box::pin(rig.served.tools.heavy_slot(&rig.slots, ctx));
        if conn == 2 {
            holding.push(soon(asked).await.unwrap());
        } else {
            assert!(poll!(&mut asked).is_pending());
            waiting.push(asked);
        }
    }
    rig.served.attach(2 + heavy, &rig.token, Some(PID)).await.unwrap();
    let ctx = rig.served.connection(2 + heavy, Some(PID));
    let over = refused(soon(rig.served.tools.heavy_slot(&rig.slots, ctx)).await);
    assert_eq!(over.message(), "too many heavy commands of this session are waiting or running");
    // A bridge that was away attaches again.
    rig.served.attach(3 + heavy, &rig.token, Some(PID)).await.unwrap();
    assert!(rig.served.tools.list_tools(rig.served.connection(3 + heavy, Some(PID))).is_ok());
    drop((holding, waiting));
    rig.host.stop().await;
}
