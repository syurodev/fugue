//! FUG-712: a store per slot, one list per session.

use fugue_hostlink::{ItemDetail, RowsUpdate, RpcFailure, SubagentRowsPage, SubagentsUpdate};
use gpui::prelude::*;
use gpui::{Entity, TestAppContext};

use super::SubagentsStore;
use crate::subagents_model::{SubagentsPhase, SubagentsRead};

const RUNS: [&str; 3] = ["demo-sub-1", "demo-sub-2", "sub-demo"];

/// The session's store and one slot store per run, each on its run.
fn three(cx: &mut TestAppContext) -> (Entity<SubagentsStore>, Vec<Entity<SubagentsStore>>) {
    let source = cx.new(|cx| SubagentsStore::demo("s".into(), cx));
    let slots: Vec<_> = RUNS
        .iter()
        .map(|run| {
            let slot = source.update(cx, |source, cx| source.follow(cx));
            slot.update(cx, |slot, cx| slot.open_run((*run).into(), cx));
            slot
        })
        .collect();
    (source, slots)
}

fn sent(store: &Entity<SubagentsStore>, cx: &mut TestAppContext) -> Vec<SubagentsRead> {
    store.update(cx, |store, _| store.take_sent())
}

/// How many reads of the list, and of rows, were sent by all of them.
fn asked(source: &Entity<SubagentsStore>, slots: &[Entity<SubagentsStore>], cx: &mut TestAppContext) -> (usize, Vec<String>) {
    let mut reads = sent(source, cx);
    for slot in slots {
        reads.extend(sent(slot, cx));
    }
    let lists = reads.iter().filter(|read| matches!(read, SubagentsRead::List { .. })).count();
    let rows = reads.into_iter().filter_map(|read| match read {
        SubagentsRead::Rows { subagent_item_id, .. } => Some(subagent_item_id),
        _ => None,
    });
    (lists, rows.collect())
}

fn page(key: &str) -> SubagentRowsPage {
    let row = fugue_hostlink::pb::transcript::TranscriptRowRecord { key: key.into(), r#type: "work".into(), ..Default::default() };
    SubagentRowsPage { rows: vec![row], ..Default::default() }
}

/// Answers a slot's read, as the host does: to the session's store.
fn answer(source: &Entity<SubagentsStore>, read: SubagentsRead, result: Result<SubagentRowsPage, ()>, cx: &mut TestAppContext) {
    let SubagentsRead::Rows { session_id, subagent_item_id, before_sequence, tag } = read else { panic!("not a read of rows") };
    let result = result.map(Box::new).map_err(|()| RpcFailure::default());
    let update = SubagentsUpdate::Rows { session_id, subagent_item_id, before_sequence, tag, result };
    source.update(cx, |source, cx| source.apply(update, cx));
}

fn keys(store: &Entity<SubagentsStore>, cx: &mut TestAppContext) -> Vec<String> {
    store.read_with(cx, |store, _| store.state().detail_rows().rows().iter().map(|row| row.key.clone()).collect())
}

/// The list the session reads, with the runs of `over` ended.
fn list_says(source: &Entity<SubagentsStore>, over: &[&str], cx: &mut TestAppContext) {
    let mut list = source.read_with(cx, |source, _| source.state().list().clone());
    for run in &mut list.runs {
        if over.contains(&run.id.as_str()) {
            run.phase = "finished".into();
        }
    }
    let read = source.update(cx, |source, cx| {
        source.retry_list(cx);
        source.take_sent()
    });
    let Some(SubagentsRead::List { session_id, tag }) = read.into_iter().next() else { panic!("no read of the list") };
    let update = SubagentsUpdate::List { session_id, tag, result: Ok(Box::new(list)) };
    source.update(cx, |source, cx| source.apply(update, cx));
}

#[gpui::test]
fn three_runs_read_the_list_once_and_each_its_own_rows(cx: &mut TestAppContext) {
    let (source, slots) = three(cx);
    let (lists, rows) = asked(&source, &slots, cx);
    assert_eq!((lists, rows), (0, RUNS.map(String::from).to_vec()));
    // Each answered, then the session says something happened.
    let (source, slots) = three(cx);
    for slot in &slots {
        for read in sent(slot, cx) {
            answer(&source, read, Ok(page("a")), cx);
        }
    }
    source.update(cx, |source, cx| source.on_transcript_event(cx));
    let (lists, rows) = asked(&source, &slots, cx);
    assert_eq!((lists, rows.len()), (1, 3));
}

#[gpui::test]
fn an_answer_lands_in_the_slot_that_asked_and_no_other(cx: &mut TestAppContext) {
    let (source, slots) = three(cx);
    let read = sent(&slots[1], cx).remove(0);
    answer(&source, read, Ok(page("second")), cx);
    assert_eq!(keys(&slots[0], cx), Vec::<String>::new());
    assert_eq!(keys(&slots[1], cx), ["second"]);
    assert_eq!(keys(&slots[2], cx), Vec::<String>::new());
    assert_eq!(keys(&source, cx), Vec::<String>::new());
}

#[gpui::test]
fn a_run_that_is_over_is_read_once_more_and_then_no_more(cx: &mut TestAppContext) {
    let (source, slots) = three(cx);
    for slot in &slots {
        for read in sent(slot, cx) {
            answer(&source, read, Ok(page("a")), cx);
        }
    }
    list_says(&source, &[RUNS[0]], cx);
    // The list said it ended: its last rows are read.
    let last = sent(&slots[0], cx);
    assert_eq!(last.len(), 1);
    assert!(sent(&slots[1], cx).is_empty(), "a running one is not read for a list");
    answer(&source, last[0].clone(), Ok(page("end")), cx);
    source.update(cx, |source, cx| source.on_transcript_event(cx));
    let (lists, rows) = asked(&source, &slots, cx);
    assert_eq!((lists, rows), (1, vec![RUNS[1].to_owned(), RUNS[2].to_owned()]));
}

#[gpui::test]
fn a_closed_slot_is_read_for_no_more(cx: &mut TestAppContext) {
    let (source, mut slots) = three(cx);
    let waited = sent(&slots[0], cx).remove(0);
    slots.remove(0);
    cx.run_until_parked();
    assert_eq!(source.update(cx, |source, _| source.followers()), 2);
    // Its answer, on the way when it closed, lands nowhere.
    answer(&source, waited, Ok(page("gone")), cx);
    assert_eq!(keys(&source, cx), Vec::<String>::new());
    assert_eq!(keys(&slots[0], cx), Vec::<String>::new());
}

#[gpui::test]
fn every_slot_asks_again_when_the_link_is_back(cx: &mut TestAppContext) {
    let (source, slots) = three(cx);
    let before: Vec<_> = slots.iter().map(|slot| sent(slot, cx).remove(0)).collect();
    // The link drops: the first read is answered with a failure, the others never.
    answer(&source, before[0].clone(), Err(()), cx);
    assert_eq!(slots[0].read_with(cx, |slot, _| slot.state().detail_phase()), SubagentsPhase::Failed);
    source.update(cx, |source, cx| source.reconnected(cx));
    let (lists, rows) = asked(&source, &[], cx);
    assert_eq!((lists, rows.len()), (1, 0));
    let again: Vec<_> = slots.iter().map(|slot| sent(slot, cx)).collect();
    assert!(again.iter().all(|reads| reads.len() == 1), "{again:?}");
    // An answer to a read sent before the drop is nobody's now.
    answer(&source, before[1].clone(), Ok(page("stale")), cx);
    assert_eq!(keys(&slots[1], cx), Vec::<String>::new());
    answer(&source, again[0][0].clone(), Ok(page("fresh")), cx);
    assert_eq!(keys(&slots[0], cx), ["fresh"]);
}

#[gpui::test]
fn a_locked_vault_wipes_every_slot_and_the_unlock_reads_each_again(cx: &mut TestAppContext) {
    let (source, slots) = three(cx);
    for slot in &slots {
        for read in sent(slot, cx) {
            answer(&source, read, Ok(page("a")), cx);
        }
    }
    source.update(cx, |source, cx| source.set_vault_locked(true, cx));
    for slot in &slots {
        assert!(slot.read_with(cx, |slot, _| slot.state().locked()));
        assert_eq!(keys(slot, cx), Vec::<String>::new());
    }
    // One opened while the vault is locked is locked too.
    let late = source.update(cx, |source, cx| source.follow(cx));
    assert!(late.read_with(cx, |slot, _| slot.state().locked()));
    asked(&source, &slots, cx);
    source.update(cx, |source, cx| source.set_vault_locked(false, cx));
    for (slot, run) in slots.iter().zip(RUNS) {
        let reads = sent(slot, cx);
        assert!(matches!(&reads[..], [SubagentsRead::Rows { subagent_item_id, .. }] if subagent_item_id == run), "{reads:?}");
    }
}

/// Two windows on one run have a store each, and both asked for the same detail.
#[gpui::test]
fn each_of_two_slots_on_one_run_takes_one_of_the_two_answers(cx: &mut TestAppContext) {
    use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptRowRecord, TranscriptRowSpec};
    let source = cx.new(|cx| SubagentsStore::demo("s".into(), cx));
    let slots: Vec<_> = (0..2).map(|_| source.update(cx, |source, cx| source.follow(cx))).collect();
    for slot in &slots {
        let spec = TranscriptRowSpec { opens: true, ..Default::default() };
        let item = TranscriptRowItem { item_id: "t1".into(), sequence: 1, revision: 1, spec: Some(spec), ..Default::default() };
        let row = TranscriptRowRecord { key: "k1".into(), item_id: "t1".into(), r#type: "tool".into(), ..Default::default() };
        slot.update(cx, |slot, cx| {
            slot.seed_detail(RUNS[0], SubagentRowsPage { rows: vec![row], items: vec![item], ..Default::default() }, cx);
            slot.toggle_open("tool:t1", false, 0, cx);
        });
    }
    let answer = || {
        let detail = ItemDetail {
            item_id: "t1".into(),
            revision: 1,
            content_locked: false,
            locked_note: String::new(),
            title: "output".into(),
            reason: String::new(),
            labels: Default::default(),
            cut: None,
            input: None,
            body: None,
        };
        RowsUpdate::Detail { session_id: "s".into(), item_id: "t1".into(), full: false, result: Ok(Box::new(detail)) }
    };
    for _ in 0..2 {
        assert!(source.update(cx, |source, cx| source.claim_rows(answer(), cx)).is_none());
    }
    assert!(source.update(cx, |source, cx| source.claim_rows(answer(), cx)).is_some(), "a third is the transcript's");
}

/// The list as read now, with each run of `phases` in that phase.
fn list_has(source: &Entity<SubagentsStore>, phases: &[(&str, &str)], cx: &mut TestAppContext) {
    let mut list = source.read_with(cx, |source, _| source.state().list().clone());
    for run in &mut list.runs {
        if let Some((_, phase)) = phases.iter().find(|(id, _)| run.id == *id) {
            run.phase = (*phase).into();
        }
    }
    source.update(cx, |source, cx| source.seed("s", list, false, Default::default(), cx));
}

/// One slot store on the first run, with nothing on its way.
fn one(cx: &mut TestAppContext) -> (Entity<SubagentsStore>, Entity<SubagentsStore>) {
    let (source, mut slots) = three(cx);
    let slot = slots.remove(0);
    let first = sent(&slot, cx).remove(0);
    answer(&source, first, Ok(page("a")), cx);
    (source, slot)
}

#[gpui::test]
fn a_run_resumed_after_its_end_is_read_once_more_when_it_ends_again(cx: &mut TestAppContext) {
    let (source, slot) = one(cx);
    for round in 0..2 {
        list_has(&source, &[(RUNS[0], "finished")], cx);
        let last = sent(&slot, cx);
        assert_eq!(last.len(), 1, "round {round}");
        answer(&source, last[0].clone(), Ok(page("end")), cx);
        list_has(&source, &[(RUNS[0], "running")], cx);
        sent(&slot, cx);
    }
}

#[gpui::test]
fn a_read_sent_before_the_run_ended_is_followed_by_another(cx: &mut TestAppContext) {
    let (source, slot) = one(cx);
    slot.update(cx, |slot, cx| slot.on_transcript_event(cx));
    let waited = sent(&slot, cx).remove(0);
    list_has(&source, &[(RUNS[0], "finished")], cx);
    assert!(sent(&slot, cx).is_empty(), "one read at a time");
    answer(&source, waited, Ok(page("half")), cx);
    assert_eq!(sent(&slot, cx).len(), 1, "its last rows may be missing");
}

#[gpui::test]
fn another_run_opened_in_a_settled_slot_is_not_taken_for_settled(cx: &mut TestAppContext) {
    let (source, slot) = one(cx);
    list_has(&source, &[(RUNS[0], "finished"), (RUNS[1], "finished")], cx);
    let last = sent(&slot, cx).remove(0);
    answer(&source, last, Ok(page("end")), cx);
    slot.update(cx, |slot, cx| slot.open_run(RUNS[1].into(), cx));
    let first = sent(&slot, cx).remove(0);
    answer(&source, first, Err(()), cx);
    list_has(&source, &[], cx);
    assert_eq!(sent(&slot, cx).len(), 1, "it has no rows yet");
}

#[gpui::test]
fn what_the_session_learns_reaches_every_slot(cx: &mut TestAppContext) {
    use crate::task_controls::TaskControls;
    use fugue_hostlink::Write;

    let (source, slot) = one(cx);
    let mut list = source.read_with(cx, |source, _| source.state().list().clone());
    list.runs.iter_mut().for_each(|run| run.task_id = "task".into());
    source.update(cx, |source, cx| source.seed("s", list, false, Default::default(), cx));
    source.update(cx, |source, cx| {
        source.set_image_scope("w".into(), "root".into(), cx);
        source.set_task_controls(TaskControls { enabled: true, ..Default::default() }, cx);
    });
    slot.update(cx, |slot, _| {
        assert_eq!(slot.scope, ("w".to_owned(), "root".to_owned()));
        let asked = slot.state.request_stop_selected("c".into());
        assert!(asked.is_some(), "the slot knows the session can stop a task");
        assert!(!slot.state.can_stop_selected(), "one stop at a time");
    });
    source.update(cx, |source, cx| source.on_task_control_written(Write::StopTask, cx));
    assert!(slot.read_with(cx, |slot, _| slot.state.can_stop_selected()), "the answer came");
}

#[gpui::test]
fn a_slots_retry_asks_the_session_for_the_list(cx: &mut TestAppContext) {
    let (source, slot) = one(cx);
    sent(&source, cx);
    slot.update(cx, |slot, cx| slot.retry_list(cx));
    assert!(matches!(&sent(&source, cx)[..], [SubagentsRead::List { .. }]));
    assert!(sent(&slot, cx).is_empty());
}
