//! The prompt queue the host holds, the host's blocked reason and the draft's workspace chip as plain tests (FUG-414).

use fugue_hostlink::{Choice, ComposerCommand, Enter, QueuedPrompt, SessionComposer};

use crate::composer_model::{Action, ComposerState, Op, Target};
use crate::composer_tests::{draft, failure, host, info, open_draft, open_with};

#[test]
fn a_draft_names_its_workspace_and_folder_and_picks_only_a_folder_the_host_listed() {
    let mut answer = draft(true);
    answer.workspace_name = "fugue".into();
    answer.usable_roots = vec!["app".into(), "docs".into()];
    let mut c = ComposerState::default();
    c.show(Target::Draft("w1".into()), None, "");
    c.on_draft(1, "w1", Ok(Box::new(answer)));
    assert_eq!(c.draft().map(|d| (d.workspace_name.as_str(), d.folder_name.as_str())), Some(("fugue", "")));
    assert!(c.pick_root("elsewhere").is_empty(), "a folder the host did not list is never asked for");
    let reads = c.pick_root("docs");
    assert!(matches!(reads.as_slice(), [ComposerCommand::ReadDraft { choice: Some(Choice { root_name, .. }), .. }] if root_name == "docs"));
}

fn held(id: &str, preview: &str) -> QueuedPrompt {
    QueuedPrompt { id: id.into(), preview: preview.into() }
}

fn queueing(queue: Vec<QueuedPrompt>) -> ComposerState {
    open_with(SessionComposer { enter: Enter::Queue, session: info("running", ""), queue, queue_max: 10, ..host() })
}

#[test]
fn when_the_host_says_queue_enter_sends_the_prompt_to_the_host_and_clears_it_only_on_accept() {
    let mut c = queueing(vec![]);
    assert_eq!(c.action(), Some(Action::Queue));
    let Some(command) = c.submit("do this next", "id1") else { panic!("no queue command") };
    assert!(matches!(&command, ComposerCommand::QueuePrompt { command_id, session_id, .. } if command_id == "id1" && session_id == "s1"));
    assert!(c.busy_with(Op::Queue));
    let refused = c.on_written(Op::Queue, "s1", Err(failure("vendor.turn_not_active")));
    assert!(refused.clear.is_none());
    assert_eq!(c.error(), Some("vendor.turn_not_active"));
    assert!(c.submit("do this next", "id2").is_some());
    let accepted = c.on_written(Op::Queue, "s1", Ok(()));
    assert_eq!(accepted.clear, Some(("s1".to_owned(), "do this next".to_owned())));
    assert!(matches!(accepted.commands.as_slice(), [ComposerCommand::ReadSession { .. }]), "the host's list is read again");
}

#[test]
fn a_blocked_enter_shows_the_hosts_reason_and_sends_nothing() {
    let c = open_with(SessionComposer {
        enter: Enter::Blocked,
        blocked_reason: "You can queue at most 10 messages while a turn is running.".into(),
        session: info("running", ""),
        queue_max: 10,
        ..host()
    });
    assert_eq!(c.action(), None);
    assert_eq!(c.blocked_reason(), Some("You can queue at most 10 messages while a turn is running."));
    assert!(!c.can_submit("hi"));
    // An empty reason is no reason, and a draft has none.
    assert_eq!(open_with(SessionComposer { enter: Enter::Blocked, ..host() }).blocked_reason(), None);
    assert_eq!(open_draft(true).blocked_reason(), None);
}

#[test]
fn the_held_prompts_come_from_the_host_and_each_or_all_can_be_cancelled() {
    let mut c = queueing(vec![held("q1", "first"), held("q2", "second")]);
    assert_eq!(c.queue().iter().map(|q| q.preview.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    assert!(c.cancel_prompt("nope", "a").is_none(), "only a prompt the host listed");
    assert!(matches!(c.cancel_prompt("q2", "a"), Some(ComposerCommand::CancelPrompts { prompt_id, .. }) if prompt_id == "q2"));
    assert!(c.busy_with(Op::CancelPrompts));
    assert!(c.cancel_all_prompts("b").is_none(), "one write at a time");
    let effect = c.on_written(Op::CancelPrompts, "s1", Ok(()));
    assert!(effect.clear.is_none(), "cancelling touches no typed text");
    assert!(matches!(effect.commands.as_slice(), [ComposerCommand::ReadSession { .. }]));
    assert!(matches!(c.cancel_all_prompts("c"), Some(ComposerCommand::CancelPrompts { prompt_id, .. }) if prompt_id.is_empty()));
    assert!(queueing(vec![]).cancel_all_prompts("d").is_none(), "nothing held, nothing to cancel");
}

#[test]
fn the_hosts_notice_and_a_cancel_note_show_until_the_next_write_and_a_notice_can_be_dismissed_with_nothing_held() {
    let notice = "2 queued messages were not sent: the vault is locked.";
    let mut c = open_with(SessionComposer { enter: Enter::Send, session: info("ready", ""), queue_notice: notice.into(), ..host() });
    assert_eq!(c.queue_notice(), Some(notice));
    // Nothing is held, so Cancel all is the way to dismiss it; the host clears the notice on any cancel.
    assert!(matches!(c.cancel_all_prompts("a"), Some(ComposerCommand::CancelPrompts { prompt_id, .. }) if prompt_id.is_empty()));
    let _ = c.on_written(Op::CancelPrompts, "s1", Ok(()));
    // The host's own line for a cancel that found nothing shows next, for this session only, and the next write clears it.
    c.on_note("s1", "That message was already sent.".into());
    assert_eq!(c.queue_notice(), Some("That message was already sent."));
    assert!(c.submit("hi", "b").is_some());
    assert_eq!(c.queue_notice(), Some(notice), "the host's notice is back once the note is gone");
    let mut other = open_with(SessionComposer { enter: Enter::Send, session: info("ready", ""), ..host() });
    other.on_note("elsewhere", "x".into());
    assert_eq!(other.queue_notice(), None);
    assert!(other.cancel_all_prompts("c").is_none(), "no queue and no notice: nothing to cancel");
}
