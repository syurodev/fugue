//! What the store does with the vault and the link for the panes it holds (FUG-662).

use fugue_hostlink::{Command, LinkState, Live, SubagentsCommand, SubagentsUpdate, Update, VaultStatus, VaultUpdate};
use gpui::TestAppContext;

use super::{apply, linked, locked, show, Linked};

fn vault(l: &Linked, seq: u64, state: &str, cx: &mut TestAppContext) {
    let status = VaultStatus { state: state.into(), ..Default::default() };
    apply(l, Update::Vault(VaultUpdate::Status { seq, result: Ok(status) }), cx);
}

fn drain(l: &mut Linked) -> Vec<Command> {
    std::iter::from_fn(|| l.sent.try_recv().ok()).collect()
}

/// Answers every list of subagents, so that one asked for later is one the unlock asked for.
fn answer_lists(l: &mut Linked, cx: &mut TestAppContext) {
    loop {
        let lists: Vec<(String, u64)> = drain(l)
            .into_iter()
            .filter_map(|c| match c {
                Command::Subagents(SubagentsCommand::List { session_id, tag }) => Some((session_id, tag)),
                _ => None,
            })
            .collect();
        if lists.is_empty() {
            return;
        }
        for (session_id, tag) in lists {
            apply(l, Update::Subagents(SubagentsUpdate::List { session_id, tag, result: Ok(Box::default()) }), cx);
        }
    }
}

/// How many of the commands read the rows of a transcript, and how many read subagents.
fn reads(sent: &[Command]) -> (usize, usize) {
    let rows = sent.iter().filter(|c| matches!(c, Command::Rows(_))).count();
    (rows, sent.iter().filter(|c| matches!(c, Command::Subagents(_))).count())
}

#[gpui::test]
fn only_an_unlocked_vault_reads_the_panes_again(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show(&l, &["a"], cx);
    vault(&l, 1, "locked", cx);
    apply(&l, Update::Live { session_id: "a".into(), live: Live::Snapshot { entries: Vec::new(), content_locked: true } }, cx);
    answer_lists(&mut l, cx);

    for (seq, state) in [(2, "a word this app does not know"), (3, "not_configured")] {
        vault(&l, seq, state, cx);
        assert_eq!(locked(&l, "a", cx), Some(true), "{state} says nothing opened");
        assert_eq!(reads(&drain(&mut l)), (0, 0), "{state}");
    }

    vault(&l, 4, "unlocked", cx);
    assert_eq!(locked(&l, "a", cx), Some(false));
    let (rows, subagents) = reads(&drain(&mut l));
    assert_eq!(rows, 1, "the transcript reads its rows again");
    assert!(subagents > 0, "the subagents list is read again");
}

#[gpui::test]
fn a_retry_under_a_link_that_is_up_sends_nothing_and_keeps_it_up(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let up = LinkState::Connected { host_version: "test".into() };
    apply(&l, Update::Link(up.clone()), cx);
    drain(&mut l);
    cx.update(|cx| l.store.update(cx, |s, cx| s.retry(cx)));
    assert!(!drain(&mut l).iter().any(|c| matches!(c, Command::Retry)));
    assert_eq!(cx.update(|cx| l.store.read(cx).link().clone()), up);

    apply(&l, Update::Link(LinkState::Disconnected), cx);
    drain(&mut l);
    cx.update(|cx| l.store.update(cx, |s, cx| s.retry(cx)));
    assert!(drain(&mut l).iter().any(|c| matches!(c, Command::Retry)));
}
