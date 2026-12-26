//! The order of the live controls: changes reach the vendor in the order they were asked, one at
//! a time, and none after its caller gave up or before the session takes it.

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Spawning, StartSpec};
use futures::FutureExt;

use super::super::controls::Action;
use super::super::live::Command;
use super::super::start::Launch;
use super::*;

/// A session with `turn-1` running.
async fn running() -> (Host, String) {
    let host = Host::start().await;
    let session = host.session().await;
    host.send("send-1", &session, "hello").await.unwrap();
    (host, session)
}

/// Holds the actor: a steer the vendor does not answer.
async fn busy(host: &Host, session: &str, command: &str) -> tokio::task::JoinHandle<Result<(), failure::Failed>> {
    host.vendor.steer_gate.hold();
    let (service, id, command) = (Arc::clone(&host.service), session.to_owned(), command.to_owned());
    let steering = tokio::spawn(async move {
        let message = ops::Message { session_id: id, text: "more".to_owned(), attachments: Vec::new() };
        service.steer_command(&command, message).await
    });
    host.vendor.steer_gate.entered.notified().await;
    steering
}

async fn settle(host: &Host, session: &str) {
    for _ in 0..4 {
        host.state(session).await;
        run_others().await;
    }
}

// Many rounds: the order in which woken tasks run is the scheduler's.
#[tokio::test(flavor = "multi_thread")]
async fn changes_asked_while_the_actor_is_busy_are_sent_in_the_order_of_the_calls() {
    let (host, session) = running().await;
    let service = &host.service;
    for round in 0..30 {
        let steering = busy(&host, &session, &format!("steer-{round}")).await;
        let ids: Vec<String> = ["a", "b", "c", "d"].iter().map(|id| format!("{id}-{round}")).collect();
        let mut auto = Box::pin(service.set_mode_command(&ids[0], &session, "auto"));
        let mut plan = Box::pin(service.set_mode_command(&ids[1], &session, "plan"));
        let toggle = |id, on| service.action_command(id, &session, Action::McpToggle("docs".to_owned(), on));
        let (mut on, mut off) = (Box::pin(toggle(&ids[2], true)), Box::pin(toggle(&ids[3], false)));
        // Each call arrives, in this order, before the actor is free.
        assert!((&mut auto).now_or_never().is_none() && (&mut plan).now_or_never().is_none());
        assert!((&mut on).now_or_never().is_none() && (&mut off).now_or_never().is_none());
        host.vendor.steer_gate.release();
        let (auto, plan, on, off) = tokio::join!(auto, plan, on, off);
        assert!(auto.is_ok() && plan.is_ok() && on.is_ok() && off.is_ok(), "round {round}");
        steering.await.unwrap().unwrap();
        let sent = host.vendor.controls();
        let sent = &sent[sent.len() - 4..];
        assert_eq!(sent, ["mode auto", "mode plan", "toggle docs true", "toggle docs false"], "round {round}");
    }
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_mode_an_effort_and_a_server_change_wait_for_the_change_before_them() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.control_gate.hold();
    let change = |command: &'static str, ask: u8| {
        let (service, id) = (Arc::clone(&host.service), session.clone());
        tokio::spawn(async move {
            match ask {
                0 => service.set_mode_command(command, &id, "auto").await.map(drop),
                1 => service.set_effort_command(command, &id, "high").await.map(drop),
                _ => service.action_command(command, &id, Action::McpToggle("docs".to_owned(), true)).await,
            }
        })
    };
    let first = change("first", 0);
    host.vendor.control_gate.entered.notified().await;
    let others = [change("mode", 0), change("effort", 1), change("server", 2)];
    settle(&host, &session).await;
    assert_eq!(host.vendor.controls(), ["mode auto"]);
    host.vendor.control_gate.release();
    first.await.unwrap().unwrap();
    for other in others {
        other.await.unwrap().unwrap();
    }
    assert_eq!(host.vendor.controls(), ["mode auto", "mode auto", "effort high", "toggle docs true"]);
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_change_whose_caller_gave_up_before_it_was_sent_is_not_sent() {
    let (host, session) = running().await;
    let frozen = freeze_time();
    let steering = busy(&host, &session, "steer-1").await;
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let changing = tokio::spawn(async move { service.set_mode_command("mode-1", &id, "auto").await });
    settle(&host, &session).await;
    tokio::time::advance(Duration::from_secs(5) + Duration::from_millis(2)).await;
    assert_eq!(changing.await.unwrap().unwrap_err().code, Code::DeadlineExceeded);
    host.vendor.steer_gate.release();
    steering.await.unwrap().unwrap();
    settle(&host, &session).await;
    assert!(host.vendor.controls().is_empty());
    drop(frozen);
    tokio::time::resume();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_server_that_hangs_on_reconnect_holds_a_mode_change_no_longer_than_its_own_limit() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let reconnecting = tokio::spawn(async move { service.action_command("mcp-1", &id, Action::McpReconnect("docs".to_owned())).await });
    host.vendor.control_gate.entered.notified().await;
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let changing = tokio::spawn(async move { service.set_mode_command("mode-1", &id, "auto").await });
    settle(&host, &session).await;
    // The five seconds of a mode change, with the reconnect still unanswered.
    tokio::time::advance(Duration::from_secs(5) + Duration::from_millis(2)).await;
    assert_eq!(changing.await.unwrap().unwrap_err().code, Code::DeadlineExceeded);
    assert_eq!(host.vendor.controls(), ["reconnect docs"]);
    host.vendor.control_gate.release();
    drop(frozen);
    tokio::time::resume();
    reconnecting.await.unwrap().unwrap();
    host.service.set_mode_command("mode-2", &session, "auto").await.unwrap();
    assert_eq!(host.vendor.controls(), ["reconnect docs", "mode auto"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_is_not_ready_takes_no_control() {
    let host = Host::start().await;
    let session = host.session().await;
    host.service.close_command("close-1", &session).await.unwrap();
    let info = host.transcripts.records().snapshot(&session).await.unwrap();
    // A new run of it that has not been told to resume yet.
    let spawning: Spawning = Box::new(|| Box::new(|_| {}));
    let process = host.service.adapter.start(&StartSpec::default(), spawning).await.unwrap();
    let events = process.take_events().unwrap();
    let why = Launch::Resume { leftover: false, stored_turns: Default::default() };
    let cwd = host.data.dir.join("repo");
    let live = host.service.install(info, cwd, Arc::from(process), events, &why).await.unwrap();
    let refused = live.call(Command::Admit).await.unwrap().unwrap_err();
    assert_eq!(refused.code, Code::VendorSessionState);
    host.stop().await;
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_change_asked_of_a_run_that_has_ended_is_not_sent_to_the_next_one() {
    let host = Host::start().await;
    let session = host.session().await;
    host.report_handle(&session).await;
    host.vendor.control_gate.hold();
    let change = |command: &'static str, mode: &'static str| {
        let (service, id) = (Arc::clone(&host.service), session.clone());
        tokio::spawn(async move { service.set_mode_command(command, &id, mode).await })
    };
    let first = change("mode-1", "auto");
    host.vendor.control_gate.entered.notified().await;
    let second = change("mode-2", "plan");
    settle(&host, &session).await;
    host.service.close_command("close-1", &session).await.unwrap();
    host.service.resume_command("resume-1", &session, host.target()).await.unwrap();
    host.vendor.control_gate.release();
    assert!(first.await.unwrap().is_err());
    assert_eq!(second.await.unwrap().unwrap_err().code, Code::VendorSessionNotFound);
    assert_eq!(host.vendor.controls(), ["mode auto"]);
    host.stop().await;
}
