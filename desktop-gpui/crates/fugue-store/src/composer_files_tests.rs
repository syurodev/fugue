//! Files on the composer state: whose they are, what goes with a write, and when they leave.

use fugue_hostlink::{ComposerCommand, VendorKind};

use crate::attach_model::tests::{bytes, offered, ok};
use crate::composer_model::{ComposerState, Op, Target};
use crate::composer_tests::{failure, open, open_draft, started};

/// Adds `names` to the shown composer, accepted and read.
fn attach(c: &mut ComposerState, names: &[&str]) {
    let key = c.key().unwrap();
    c.tray_mut(&key).prepare();
    c.tray_mut(&key).offered(names.iter().map(|n| offered(n)).collect());
    let Some(ComposerCommand::CheckFiles { ticket, .. }) = c.check_due() else { panic!("a check is due") };
    let held = c.attached().len() - names.len();
    let verdicts = c.attached().iter().take(held).map(|f| ok(&f.name)).chain(names.iter().map(|n| ok(n))).collect();
    for job in c.on_checked(ticket, Ok(verdicts)) {
        c.tray_of(job.id).unwrap().read(job.id, Ok(bytes()));
    }
}

fn names(c: &ComposerState) -> Vec<String> {
    c.attached().iter().map(|f| f.name.clone()).collect()
}

fn sent_files(command: &ComposerCommand) -> Vec<String> {
    match command {
        ComposerCommand::Send { files, .. }
        | ComposerCommand::Steer { files, .. }
        | ComposerCommand::QueuePrompt { files, .. }
        | ComposerCommand::Start { files, .. } => files.iter().map(|f| f.name.clone()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn files_alone_can_be_sent_and_leave_only_when_the_host_takes_them() {
    for (state, op) in [("ready", Op::Send), ("running", Op::Steer)] {
        let mut c = open(state, "");
        assert!(!c.can_submit(""));
        attach(&mut c, &["a.txt"]);
        assert!(c.can_submit(""));
        let command = c.submit("", "id1").unwrap();
        assert_eq!(sent_files(&command), ["a.txt"]);
        assert_eq!(names(&c), ["a.txt"], "held while the write is out");
        c.on_written(op, "s1", Ok(()));
        assert!(names(&c).is_empty());
    }
}

#[test]
fn a_failed_send_keeps_them_and_the_retry_sends_the_same_under_the_same_id() {
    let mut c = open("ready", "");
    attach(&mut c, &["a.txt"]);
    let first = c.submit("hi", "id1").unwrap();
    c.remember(&first);
    c.on_written(Op::Send, "s1", Err(failure("unavailable")));
    assert_eq!(names(&c), ["a.txt"]);
    let again = c.submit("hi", "id2").unwrap();
    assert_eq!(sent_files(&again), sent_files(&first));
    assert!(matches!(&again, ComposerCommand::Send { command_id, .. } if command_id == "id1"), "the same id");
    c.on_written(Op::Send, "s1", Err(failure("unavailable")));
    // The host's id covers the text only, so other files are another send.
    attach(&mut c, &["b.txt"]);
    assert!(matches!(c.submit("hi", "id3"), Some(ComposerCommand::Send { command_id, .. }) if command_id == "id3"));
}

#[test]
fn a_pending_file_holds_send() {
    let mut c = open("ready", "");
    let key = c.key().unwrap();
    c.tray_mut(&key).prepare();
    assert!(!c.can_submit("hi") && c.submit("hi", "id1").is_none());
    assert!(c.writing(), "a released pane's composer is kept for the answer");
    assert_eq!(c.files_block().as_deref(), Some("Checking files\u{2026}"));
}

#[test]
fn files_belong_to_their_session_and_go_with_it() {
    let mut c = open("ready", "");
    attach(&mut c, &["a.txt"]);
    c.show(Target::Session("s2".into()), None, "");
    assert!(names(&c).is_empty());
    c.show(Target::Session("s1".into()), None, "");
    assert_eq!(names(&c), ["a.txt"]);
    c.drop_files("s1");
    assert!(names(&c).is_empty());
}

#[test]
fn a_draft_sends_its_files_and_a_failed_first_send_hands_them_to_the_session() {
    let mut c = open_draft(false);
    attach(&mut c, &["a.txt"]);
    let command = c.submit("", "id1").unwrap();
    assert_eq!(sent_files(&command), ["a.txt"]);
    let effect = c.on_started("draft:w1", Ok(started("new", "id1", Err(failure("unavailable")))));
    let handoff = effect.handoff.unwrap();
    let mut session = ComposerState::default();
    session.show(Target::Session("new".into()), None, "");
    session.adopt(handoff);
    assert_eq!(names(&session), ["a.txt"]);
    assert!(names(&c).is_empty());
}

#[test]
fn a_draft_whose_first_send_is_accepted_is_emptied() {
    let mut c = open_draft(false);
    attach(&mut c, &["a.txt"]);
    c.submit("go", "id1").unwrap();
    c.on_started("draft:w1", Ok(started("new", "id1", Ok(()))));
    assert!(c.files.is_empty());
}

#[test]
fn a_question_names_the_vendor_of_the_shown_target() {
    let mut c = open_draft(false);
    let key = c.key().unwrap();
    c.tray_mut(&key).prepare();
    c.tray_mut(&key).offered(vec![offered("a.txt")]);
    assert!(matches!(c.check_due(), Some(ComposerCommand::CheckFiles { vendor: VendorKind::Claude, session_id: None, .. })));
}
