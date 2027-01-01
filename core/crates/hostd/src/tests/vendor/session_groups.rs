//! A group of tools that never ask, over the session tool service: listed, called and
//! pre-approved for its role alone, and bounded in its arguments.

use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use fugue_rpc::ErrorCode;
use futures::future::BoxFuture;
use futures::FutureExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::session_heavy::until;
use super::session_tools::{spec, started, Served, PID};
use super::*;
use crate::services::sessiontools::{Later, Outcome, SessionBinding, Tool, ToolGroup, RUNNING};

const NAME: &str = "fugue_test_echo";

struct Echo(&'static str);

impl ToolGroup for Echo {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { name: NAME, description: "Echo".to_owned(), input_schema: r#"{"type":"object"}"# }]
    }

    fn available(&self, role: &str) -> bool {
        role == self.0
    }

    fn arguments_limit(&self, _tool: &str) -> usize {
        8
    }

    fn call<'a>(
        &'a self,
        caller: &'a SessionBinding,
        _tool: &'static str,
        arguments: Vec<u8>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        let text = format!("{} {}", caller.session_id, String::from_utf8_lossy(&arguments));
        async move { Outcome { text, is_error: false, later: None, sent: None } }.boxed()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_is_listed_called_and_pre_approved_for_its_role_alone() {
    for (role, has) in [("assistant", true), ("member", false)] {
        let host = Host::start().await;
        host.service.tokens().groups().add(Arc::new(Echo(role)));
        let (session, token) = started(&host, "start-1", PID).await;
        let approved = spec(&host).bridge_pre_approved;
        assert_eq!(approved.contains(&NAME.to_owned()), has, "{role}: {approved:?}");
        let served = Served::over(&host);
        served.attach(1, &token, Some(PID)).await.unwrap();
        let ctx = served.connection(1, Some(PID));
        let listed = served.tools.list_tools(ctx).unwrap().tools;
        assert_eq!(listed.iter().any(|tool| tool.name == NAME), has, "{role}");
        let call = |arguments: &str| {
            let arguments = arguments.as_bytes().to_vec();
            pb::CallToolRequest { name: NAME.to_owned(), arguments, ..Default::default() }
        };
        let answer = served.tools.call_tool(ctx, call("12345678")).await;
        match has {
            true => assert_eq!(answer.unwrap().text, format!("{session} 12345678")),
            false => assert_eq!(answer.unwrap_err().code(), ErrorCode::NotFound),
        }
        if has {
            let too_large = served.tools.call_tool(ctx, call("123456789")).await;
            assert_eq!(too_large.unwrap_err().code(), ErrorCode::InvalidArgument);
        }
    }
}

/// Answers only once the test says so, by calling itself again. It counts the answers that left,
/// and may hold that second call until the test lets it go.
#[derive(Default)]
struct Waits(Mutex<Option<oneshot::Receiver<()>>>, Arc<AtomicUsize>, Mutex<Option<oneshot::Receiver<()>>>);

impl ToolGroup for Waits {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { name: NAME, description: "Waits".to_owned(), input_schema: r#"{"type":"object"}"# }]
    }

    fn available(&self, _role: &str) -> bool {
        true
    }

    fn arguments_limit(&self, _tool: &str) -> usize {
        8
    }

    fn call<'a>(
        &'a self,
        _caller: &'a SessionBinding,
        _tool: &'static str,
        arguments: Vec<u8>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        let later = (arguments == b"first").then(|| {
            let released = self.0.lock().unwrap().take().unwrap();
            Later { ready: async move { drop(released.await) }.boxed(), arguments: b"then".to_vec() }
        });
        let text = String::from_utf8_lossy(&arguments).into_owned();
        let count = Arc::clone(&self.1);
        let held = (arguments == b"then").then(|| self.2.lock().unwrap().take()).flatten();
        let sent: Option<Box<dyn FnOnce() + Send>> = Some(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        async move {
            if let Some(held) = held {
                drop(held.await);
            }
            Outcome { text, is_error: false, later, sent }
        }
        .boxed()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_waits_holds_no_place_of_the_run_and_takes_its_wait_with_it() {
    let host = Host::start().await;
    let waits = Arc::new(Waits::default());
    host.service.tokens().groups().add(Arc::clone(&waits) as Arc<dyn ToolGroup>);
    let (_, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    let ctx = served.connection(1, Some(PID));
    let binding = host.service.tokens().verify(&token).unwrap();
    let limits = host.service.tokens().limits(&binding).unwrap();
    let call = || pb::CallToolRequest { name: NAME.to_owned(), arguments: b"first".to_vec(), ..Default::default() };

    // One that is dropped drops what it waited for.
    let (release, released) = oneshot::channel();
    *waits.0.lock().unwrap() = Some(released);
    let mut dropped = Box::pin(served.tools.call_tool(ctx, call()));
    tokio::select! {
        _ = &mut dropped => panic!("answered before the wait was over"),
        () = until("the place is given back", || waits.0.lock().unwrap().is_none() && limits.free() == RUNNING) => {}
    }
    assert!(!release.is_closed());
    drop(dropped);
    assert!(release.is_closed());
    let sent = || waits.1.load(Ordering::SeqCst);
    assert_eq!(sent(), 0);

    let (release, released) = oneshot::channel();
    *waits.0.lock().unwrap() = Some(released);
    let mut waiting = Box::pin(served.tools.call_tool(ctx, call()));
    tokio::select! {
        _ = &mut waiting => panic!("answered before the wait was over"),
        () = until("the place is given back", || waits.0.lock().unwrap().is_none() && limits.free() == RUNNING) => {}
    }
    release.send(()).unwrap();
    assert_eq!(waiting.await.unwrap().text, "then");
    // Only the answer that left, and it alone.
    assert_eq!(sent(), 1);

    // Dropped while the rest of it runs: the job goes on, and what it answers never leaves.
    let (release, released) = oneshot::channel();
    *waits.0.lock().unwrap() = Some(released);
    let (go, held) = oneshot::channel();
    *waits.2.lock().unwrap() = Some(held);
    release.send(()).unwrap();
    let mut cut = Box::pin(served.tools.call_tool(ctx, call()));
    tokio::select! {
        _ = &mut cut => panic!("answered while held"),
        () = until("the rest runs", || waits.2.lock().unwrap().is_none() && limits.free() < RUNNING) => {}
    }
    drop(cut);
    go.send(()).unwrap();
    until("the job is over", || limits.free() == RUNNING).await;
    assert_eq!(sent(), 1);

    // The session lost its token while it waited: nothing more is done for it.
    let (release, released) = oneshot::channel();
    *waits.0.lock().unwrap() = Some(released);
    let mut revoked = Box::pin(served.tools.call_tool(ctx, call()));
    tokio::select! {
        _ = &mut revoked => panic!("answered before the wait was over"),
        () = until("the place is given back", || waits.0.lock().unwrap().is_none() && limits.free() == RUNNING) => {}
    }
    host.service.tokens().revoke_all();
    release.send(()).unwrap();
    assert!(revoked.await.is_err());
    assert_eq!(sent(), 1);
}

#[derive(Default)]
struct GuardGroup {
    refused: Mutex<Vec<(&'static str, fugue_platform::errcode::Code)>>,
    started: tokio::sync::Notify,
    cancelled: tokio::sync::Notify,
}

impl ToolGroup for GuardGroup {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { name: NAME, description: "Guard".to_owned(), input_schema: r#"{"type":"object"}"# }]
    }

    fn available(&self, _role: &str) -> bool {
        true
    }

    fn arguments_limit(&self, _tool: &str) -> usize {
        4
    }

    fn on_refused<'a>(&'a self, _caller: &'a SessionBinding, tool: &'static str, code: fugue_platform::errcode::Code) -> BoxFuture<'a, ()> {
        self.refused.lock().unwrap().push((tool, code));
        async {}.boxed()
    }

    fn call<'a>(
        &'a self,
        _caller: &'a SessionBinding,
        _tool: &'static str,
        _arguments: Vec<u8>,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Outcome> {
        async move {
            self.started.notify_waiters();
            cancel.cancelled().await;
            self.cancelled.notify_waiters();
            Outcome { text: "cancelled".to_owned(), is_error: true, later: None, sent: None }
        }
        .boxed()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn group_refusal_calls_on_refused_and_drop_cancels_token() {
    let host = Host::start().await;
    let group = Arc::new(GuardGroup::default());
    host.service.tokens().groups().add(Arc::clone(&group) as Arc<dyn ToolGroup>);
    let (_, token) = started(&host, "start-1", PID).await;
    let served = Served::over(&host);
    served.attach(1, &token, Some(PID)).await.unwrap();
    let ctx = served.connection(1, Some(PID));

    // Item 14: oversized arguments through real call_tool -> call_group invoke on_refused.
    let big = pb::CallToolRequest { name: NAME.to_owned(), arguments: b"12345".to_vec(), ..Default::default() };
    let err = served.tools.call_tool(ctx, big).await.unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(*group.refused.lock().unwrap(), vec![(NAME, fugue_platform::errcode::Code::InvalidArgument)]);

    // Item 13: dropping the real call_tool -> call_group future cancels the passed token.
    let ok = pb::CallToolRequest { name: NAME.to_owned(), arguments: b"ok".to_vec(), ..Default::default() };
    let cancel_wait = group.cancelled.notified();
    tokio::pin!(cancel_wait);
    cancel_wait.as_mut().enable();
    {
        let start_wait = group.started.notified();
        tokio::pin!(start_wait);
        start_wait.as_mut().enable();
        let fut = served.tools.call_tool(ctx, ok);
        tokio::pin!(fut);
        tokio::select! {
            _ = &mut fut => panic!("call_group returned before drop"),
            () = start_wait => {}
        }
    }
    tokio::time::timeout(std::time::Duration::from_secs(2), cancel_wait).await.unwrap();
}
