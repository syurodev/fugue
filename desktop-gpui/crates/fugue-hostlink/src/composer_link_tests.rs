//! Tests of the composer link: its commands, their answers and the lines the host sends.

use super::super::composer_menu::MenuRead;
use super::*;

#[test]
fn each_read_takes_a_higher_number_than_the_one_before() {
    let (a, b, c) = (next_seq(), next_seq(), next_seq());
    assert!(a < b && b < c);
}

#[test]
fn a_command_prints_no_prompt() {
    let send = ComposerCommand::Send { command_id: "c".into(), session_id: "s".into(), text: "private words".into(), files: vec![] };
    let start = ComposerCommand::Start {
        command_id: "c".into(),
        send_id: "c.send".into(),
        spec: StartSpec::default(),
        text: "private words".into(),
        files: vec![],
        requester: 0,
    };
    for text in [format!("{send:?}"), format!("{start:?}")] {
        assert!(!text.contains("private") && text.contains("text_bytes: 13"), "{text}");
    }
}

#[tokio::test]
async fn with_no_connection_every_command_is_answered_so_the_ui_never_waits() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let updates = Updates::new(tx);
    refuse(
        &updates,
        ComposerCommand::Start {
            command_id: "c".into(),
            send_id: "c.send".into(),
            spec: StartSpec::default(),
            text: "t".into(),
            files: vec![],
            requester: 0,
        },
    );
    refuse(&updates, ComposerCommand::Send { command_id: "c".into(), session_id: "s".into(), text: "t".into(), files: vec![] });
    refuse(&updates, ComposerCommand::ReadSession { session_id: "s".into() });
    refuse(&updates, ComposerCommand::BackgroundTask { command_id: "c".into(), session_id: "s".into(), tool_use_id: "i1".into() });
    refuse(&updates, ComposerCommand::StopTask { command_id: "c".into(), session_id: "s".into(), task_id: "t1".into() });
    let read = MenuRead::Find { workspace_id: "w".into(), query: "typed words".into() };
    let menu = ComposerCommand::Menu { ticket: 7, session_id: None, requester: 1, read };
    assert!(!format!("{menu:?}").contains("typed"));
    refuse(&updates, menu);
    refuse(&updates, ComposerCommand::SendNow { command_id: "c".into(), session_id: "s".into(), item_id: "i2".into() });
    let mut kinds = Vec::new();
    while let Ok(Update::Composer(update)) = rx.try_recv() {
        kinds.push(match update {
            ComposerUpdate::Started { result, .. } => {
                assert!(result.is_err());
                "started"
            }
            ComposerUpdate::Written { op, result, .. } => {
                assert_eq!(result.err().map(|f| f.code), Some("unavailable".to_owned()));
                match op {
                    Write::BackgroundTask => "background",
                    Write::StopTask => "stop",
                    _ => "written",
                }
            }
            ComposerUpdate::Checked { .. } => "checked",
            ComposerUpdate::State { .. } => "state",
            ComposerUpdate::Draft { .. } => "draft",
            ComposerUpdate::Menu { ticket, result, .. } => {
                assert_eq!((ticket, result.is_err()), (7, true));
                "menu"
            }
            ComposerUpdate::Hurried { item_id, result, .. } => {
                assert_eq!((item_id.as_str(), result.is_err()), ("i2", true));
                "hurried"
            }
            ComposerUpdate::Note { .. } | ComposerUpdate::Line { .. } => "note",
        });
    }
    assert_eq!(kinds, ["started", "written", "state", "background", "stop", "menu", "hurried"]);
}
