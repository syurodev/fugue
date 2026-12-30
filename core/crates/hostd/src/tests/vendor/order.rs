//! The order of the live controls: the changes of one line reach the vendor in the order they were
//! asked, one at a time, no line waits for another, and nothing is sent after its caller gave up
//! or before the session takes it.

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Spawning, StartSpec};
use futures::FutureExt;

use super::super::controls::Action;
use super::super::line::Line;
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
        let message = ops::Message { session_id: id, text: "more".to_owned(), attachments: Vec::new(), files: Vec::new() };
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
        let of = |kind: &str| sent.iter().filter(|request| request.starts_with(kind)).cloned().collect::<Vec<_>>();
        assert_eq!(of("mode"), ["mode auto", "mode plan"], "round {round}");
        assert_eq!(of("toggle"), ["toggle docs true", "toggle docs false"], "round {round}");
    }
    host.stop().await;
}

/// One change of each kind, by number: two of the mode, of the model or effort, of the servers.
fn change(host: &Host, session: &str, command: &str, ask: usize) -> tokio::task::JoinHandle<Result<(), failure::Failed>> {
    let (service, id, command) = (Arc::clone(&host.service), session.to_owned(), command.to_owned());
    tokio::spawn(async move {
        let toggle = |on| Action::McpToggle("docs".to_owned(), on);
        match ask {
            0 => service.set_mode_command(&command, &id, "auto").await.map(drop),
            1 => service.set_mode_command(&command, &id, "plan").await.map(drop),
            2 => service.set_effort_command(&command, &id, "high").await.map(drop),
            3 => service.set_model_command(&command, &id, "opus").await.map(drop),
            4 => service.action_command(&command, &id, toggle(true)).await,
            _ => service.action_command(&command, &id, toggle(false)).await,
        }
    })
}

const REQUESTS: [&str; 6] = ["mode auto", "mode plan", "effort high", "model opus", "toggle docs true", "toggle docs false"];

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_change_waits_for_the_one_before_it_in_its_line_and_for_no_other() {
    for held in [0, 2, 4] {
        let host = Host::start().await;
        let session = host.session().await;
        host.vendor.control_gate.hold();
        let first = change(&host, &session, "first", held);
        host.vendor.control_gate.entered.notified().await;
        host.vendor.control_gate.let_others_by();
        let next = change(&host, &session, "next", held + 1);
        settle(&host, &session).await;
        assert_eq!(host.vendor.controls(), [REQUESTS[held]], "a change overtook the one before it");
        // The first of each other line goes through at once.
        for other in [0, 2, 4].into_iter().filter(|other| *other != held) {
            change(&host, &session, &format!("other-{other}"), other).await.unwrap().unwrap();
            assert_eq!(host.vendor.controls().last().unwrap(), REQUESTS[other]);
        }
        host.vendor.control_gate.release();
        first.await.unwrap().unwrap();
        next.await.unwrap().unwrap();
        assert_eq!(host.vendor.controls().last().unwrap(), REQUESTS[held + 1]);
        host.stop().await;
    }
}

// One thread: the steps below rely on it.
#[tokio::test]
async fn a_server_that_hangs_on_reconnect_keeps_no_mode_from_the_vendor() {
    let host = Host::start().await;
    let session = host.session().await;
    host.vendor.control_gate.hold();
    let (service, id) = (Arc::clone(&host.service), session.clone());
    let reconnecting = tokio::spawn(async move { service.action_command("mcp-1", &id, Action::McpReconnect("docs".to_owned())).await });
    host.vendor.control_gate.entered.notified().await;
    host.vendor.control_gate.let_others_by();
    host.service.set_mode_command("mode-1", &session, "plan").await.unwrap();
    assert_eq!(host.vendor.controls(), ["reconnect docs", "mode plan"]);
    host.vendor.control_gate.release();
    reconnecting.await.unwrap().unwrap();
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_change_that_cannot_be_sent_in_time_says_so_and_may_be_asked_again() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    host.vendor.control_gate.hold();
    let first = change(&host, &session, "mode-1", 0);
    host.vendor.control_gate.entered.notified().await;
    let second = change(&host, &session, "mode-2", 1);
    settle(&host, &session).await;
    // A second before the five a mode change is answered in.
    tokio::time::advance(Duration::from_secs(4) + Duration::from_millis(2)).await;
    settle(&host, &session).await;
    assert!(second.is_finished(), "the change still waits a second before its caller gives up");
    let refused = second.await.unwrap().unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::VendorSessionState, failure::NOTHING_SENT));
    assert_eq!(host.vendor.controls(), ["mode auto"]);
    host.vendor.control_gate.release();
    drop(frozen);
    tokio::time::resume();
    first.await.unwrap().unwrap();
    // The same command, which reached nothing the first time.
    change(&host, &session, "mode-2", 1).await.unwrap().unwrap();
    assert_eq!(host.vendor.controls(), ["mode auto", "mode plan"]);
    host.stop().await;
}

// One thread: the paused clock needs it.
#[tokio::test]
async fn a_turn_that_came_in_time_is_not_used_once_the_caller_stopped_waiting() {
    let host = Host::start().await;
    let session = host.session().await;
    let frozen = freeze_time();
    let place = host.service.place(&session, Duration::from_secs(5), Some(Line::Model));
    let admitted = host.service.admitted(&session, place).await.unwrap();
    assert!(host.service.sending(&admitted).is_ok());
    // As long as a slow read of the record may take.
    tokio::time::advance(Duration::from_secs(4) + Duration::from_millis(2)).await;
    let refused = host.service.sending(&admitted).err().unwrap();
    assert_eq!(refused.message(), failure::NOTHING_SENT);
    drop(admitted);
    drop(frozen);
    tokio::time::resume();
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
    assert_eq!(changing.await.unwrap().unwrap_err().message(), failure::NOTHING_SENT);
    host.vendor.steer_gate.release();
    steering.await.unwrap().unwrap();
    settle(&host, &session).await;
    assert!(host.vendor.controls().is_empty());
    drop(frozen);
    tokio::time::resume();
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
    let why = Launch::Resume { resuming: host.service.resuming(&session), leftover: false, stored_turns: Default::default() };
    let cwd = host.data.dir.join("repo");
    let live = host.service.install(info, cwd, Arc::from(process), events, &why, None).await.unwrap();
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
