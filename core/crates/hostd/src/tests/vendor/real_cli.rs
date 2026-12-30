//! What the first trial with the real CLI showed (FUG-660): a tool call that ran when its process
//! ended, a steered message's row, and what the log lines name.

use fugue_transcript::{Content, Item, Kind, Metadata, ToolCallContent, ToolCallMetadata};
use fugue_vendor_contract::Observation;

use fugue_vendor_contract::turn_not_running;

use super::approvals::{permission, question, reply};
use super::*;

/// A command the CLI is running: a top-level call, under no subagent.
fn call(session: &str, id: &str, status: &str) -> Observation {
    let item = Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: "turn-1".to_owned(),
        kind: Kind::ToolCall,
        metadata: Some(Metadata::ToolCall(ToolCallMetadata {
            tool_name: "Bash".to_owned(),
            status: status.to_owned(),
            ..Default::default()
        })),
        content: Some(Content::ToolCall(ToolCallContent { input: r#"{"command":"sleep 20"}"#.to_owned(), ..Default::default() })),
        ..Default::default()
    };
    Observation { records: vec![item], ..Default::default() }
}

async fn statuses(host: &Host, session: &str) -> Vec<String> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    items.into_iter().filter(|item| item.kind == "tool_call").map(|item| item.metadata.status).collect()
}

/// A session with one call done, one pending and one running.
async fn calling(host: &Host) -> String {
    let session = host.session().await;
    host.send("send-1", &session, "wait").await.unwrap();
    for (id, status) in [("toolu_1", "succeeded"), ("toolu_2", "pending"), ("toolu_3", "running")] {
        host.vendor.emit(call(&session, id, status));
        host.until(&session, |event| event.kind == "TranscriptItemRecorded" && event.metadata.item_id == id).await;
    }
    session
}

const SETTLED: [&str; 3] = ["succeeded", "unknown", "unknown"];

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_runs_when_its_session_is_closed_does_not_run_for_ever() {
    let host = Host::start().await;
    let session = calling(&host).await;
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    assert_eq!(statuses(&host, &session).await, SETTLED);
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let kept = items.iter().find(|item| item.id == "toolu_2").unwrap();
    let content = host.transcripts.records().open_payload(&session, &kept.payload_id).await.unwrap();
    assert!(String::from_utf8_lossy(content.reveal()).contains("sleep 20"), "the input stays");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_is_settled_when_its_vendor_exits_and_when_the_host_stops() {
    let host = Host::start().await;
    let session = calling(&host).await;
    host.vendor.crash();
    host.until(&session, of("VendorSessionClosed")).await;
    assert_eq!(statuses(&host, &session).await, SETTLED);
    host.stop().await;

    let host = Host::start().await;
    let session = calling(&host).await;
    host.service.close(Duration::from_secs(10)).await;
    assert_eq!(statuses(&host, &session).await, SETTLED);
    host.stop().await;
}

/// The calls an earlier run of the host left are settled when the session is resumed or closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_an_earlier_host_left_is_settled_at_the_resume_and_at_the_close() {
    for resume in [true, false] {
        let host = Host::start().await;
        let session = calling(&host).await;
        host.report_handle(&session).await;
        let (host, _dead) = host.crashed().await;
        assert_eq!(statuses(&host, &session).await, ["succeeded", "pending", "running"]);
        if resume {
            let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
            host.service.resume_command("resume-1", &session, target).await.unwrap();
        } else {
            assert!(host.service.close_command("close-1", &session).await.unwrap());
        }
        assert_eq!(statuses(&host, &session).await, SETTLED, "resume={resume}");
        host.stop().await;
    }
}

async fn said(host: &Host, session: &str) -> Vec<String> {
    let items = host.transcripts.records().transcript(session, 0, 100).await.unwrap();
    let mut said = Vec::new();
    for item in items.iter().filter(|item| item.kind == "user_message") {
        let content = host.transcripts.records().open_payload(session, &item.payload_id).await.unwrap();
        said.push(format!("{} {}", item.turn_id, String::from_utf8_lossy(content.reveal())));
    }
    said
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steered_message_is_a_row_once_and_only_when_the_vendor_took_it() {
    let host = Host::start().await;
    let session = host.session().await;
    let message =
        |text: &str| ops::Message { session_id: session.clone(), text: text.to_owned(), attachments: Vec::new(), files: Vec::new() };
    host.send("send-1", &session, "first words").await.unwrap();
    host.vendor.emit(call(&session, "toolu_1", "running"));
    host.until(&session, |event| event.kind == "TranscriptItemRecorded" && event.metadata.item_id == "toolu_1").await;
    // The vendor is asked and does not take it: no row.
    *host.vendor.steer_refused.lock().unwrap() = Some(turn_not_running);
    host.service.steer_command("steer-0", message("not taken")).await.unwrap_err();
    assert_eq!(said(&host, &session).await.len(), 1);
    host.service.steer_command("steer-1", message("second words")).await.unwrap();
    // The same command again adds nothing.
    host.service.steer_command("steer-1", message("second words")).await.unwrap();
    let rows = said(&host, &session).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[1].starts_with("turn-1 ") && rows[1].contains("second words"), "{rows:?}");
    let items = host.transcripts.records().transcript(&session, 0, 100).await.unwrap();
    let kinds: Vec<(&str, &str)> = items.iter().map(|item| (item.kind.as_str(), item.metadata.origin.as_str())).collect();
    assert_eq!(kinds, [("user_message", "user"), ("tool_call", ""), ("user_message", "user")]);

    // Refused: the turn ended.
    host.vendor.emit(completed("turn-1"));
    host.until(&session, of("VendorTurnEnded")).await;
    host.service.steer_command("steer-2", message("too late")).await.unwrap_err();
    assert_eq!(said(&host, &session).await.len(), 2);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_log_line_names_the_tool_and_never_one_that_could_carry_text() {
    let (host, _session) = Host::working().await;
    let ticket = host.ask(permission("ask-1", "turn-1")).await;
    host.approvals().answer(reply(&ticket, "answer-1", "answered", "allow")).await.unwrap();
    host.answered(1).await;
    for (id, name) in [("ask-2", "mcp__notes_of_someone__read"), ("ask-3", "notesofsomeone")] {
        host.ask(fugue_vendor_contract::ServerRequest { summary: name.to_owned(), ..permission(id, "turn-1") }).await;
    }
    // A question is the CLI's own tool, whatever its summary says.
    host.ask(question("ask-4", false)).await;
    // A card can be up before its line is written. The last line written means all of them are.
    let written = async {
        while !(host.log().contains("approval answered") && host.log().contains("tool_name=AskUserQuestion")) {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(30), written).await.is_ok(), "{}", host.log());
    let log = host.log();
    assert!(log.contains("approval relayed") && log.contains("method=can_use_tool tool_name=Bash"), "{log}");
    assert!(log.contains("approval answered"), "{log}");
    assert!(log.contains("tool_name=AskUserQuestion"), "{log}");
    assert!(!log.contains("tool_name=can_use_tool") && !log.contains("of_someone") && !log.contains("ofsomeone"), "{log}");
    host.stop().await;
}

/// A mode the vendor reported and the actor has not read yet is stored as the session ends: a
/// resume sets the stored one.
#[tokio::test(flavor = "multi_thread")]
async fn a_mode_reported_as_the_session_ends_is_stored() {
    for exits in [false, true] {
        let host = Host::start().await;
        let session = host.session().await;
        *host.vendor.mode.lock().unwrap() = "plan".to_owned();
        if exits {
            host.vendor.crash();
            host.until(&session, of("VendorSessionClosed")).await;
        } else {
            assert!(host.service.close_command("close-1", &session).await.unwrap());
        }
        let stored = host.transcripts.records().snapshot(&session).await.unwrap().permission_mode;
        assert_eq!(stored, "plan", "exits={exits}");
        host.stop().await;
    }
}
