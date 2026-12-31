//! Where the host's words about a turn stand (FUG-711): under a message the host marks as unanswered, until a row that
//! answers it is there or the turn ends.

use std::sync::atomic::{AtomicU64, Ordering};

use fugue_hostlink::pb::transcript::{TranscriptRowItem, TranscriptWorkGroup};
use fugue_hostlink::Handle;
use gpui::{Entity, TestAppContext};

use super::*;
use crate::{Shimmer, TranscriptRowRecord};

/// A row as the host marks it: `old` of an earlier turn, `asked` the unanswered message, `hooks` a group of hook runs,
/// anything else a row of the newest turn.
fn row(key: &str, what: &str) -> TranscriptRowRecord {
    let kind = match what {
        "asked" => "user",
        "hooks" => "work",
        "old" => "assistant",
        other => other,
    };
    TranscriptRowRecord {
        key: key.into(),
        r#type: kind.into(),
        item_id: key.into(),
        current_turn: what != "old",
        unanswered: what == "asked",
        preamble: what == "hooks",
        ..Default::default()
    }
}

fn words(label: &str) -> Option<LiveTurn> {
    Some(LiveTurn { label: label.into(), tokens: "9 thinking tokens".into() })
}

fn report(t: &Entity<Transcript>, list: &[(&str, &str)], cx: &mut TestAppContext) {
    give(t, list.iter().map(|(key, what)| row(key, what)).collect(), cx);
}

/// Each read is newer than the one before, or a shorter list would be taken for an old answer.
fn give(t: &Entity<Transcript>, rows: Vec<TranscriptRowRecord>, cx: &mut TestAppContext) {
    static READ: AtomicU64 = AtomicU64::new(100);
    let sequence = READ.fetch_add(1, Ordering::Relaxed);
    let tick = TranscriptRowItem { item_id: "tick".into(), sequence, ..Default::default() };
    t.update(cx, |t, cx| t.report_rows("s", rows, vec![tick], cx));
}

fn state(t: &Entity<Transcript>, turn: Option<LiveTurn>, idle: bool, cx: &mut TestAppContext) {
    t.update(cx, |t, cx| {
        t.set_live_turn(turn, cx);
        t.set_turn(false, idle, cx);
    });
}

fn work(t: &Entity<Transcript>, cx: &mut TestAppContext) {
    state(t, words("Requesting\u{2026}"), false, cx);
}

fn gap(t: &Entity<Transcript>, cx: &mut TestAppContext) -> Option<String> {
    t.read_with(cx, |t, _| t.gap_words().map(str::to_owned))
}

const ASKED: [(&str, &str); 2] = [("a1", "old"), ("u2", "asked")];

/// A session whose last turn has ended.
fn idle(cx: &mut TestAppContext) -> Entity<Transcript> {
    let t = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    report(&t, &ASKED[..1], cx);
    state(&t, None, true, cx);
    t
}

#[gpui::test]
fn the_words_wait_for_a_row_that_answers_the_message(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    assert_eq!(gap(&t, cx), None, "the message has not arrived");
    report(&t, &ASKED, cx);
    assert_eq!(gap(&t, cx).as_deref(), Some("Requesting\u{2026}"));
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Words);
    report(&t, &[ASKED[0], ("u2", "user"), ("w", "work")], cx);
    assert_eq!(gap(&t, cx), None, "the first row takes their place");
}

#[gpui::test]
fn the_rows_alone_say_it_whichever_of_rows_and_state_comes_first(cx: &mut TestAppContext) {
    let t = idle(cx);
    report(&t, &ASKED, cx);
    work(&t, cx);
    assert!(gap(&t, cx).is_some(), "the rows were first");
}

#[gpui::test]
fn hook_runs_stand_above_the_words(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    let group = TranscriptWorkGroup { header: "Worked".into(), ..Default::default() };
    let hooks = TranscriptRowRecord { group: Some(group), ..row("h", "hooks") };
    give(&t, vec![row("u2", "asked"), hooks], cx);
    assert!(gap(&t, cx).is_some());
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Words);
    // Nor does the group go on shimmering in their stead once they are gone.
    t.update(cx, |t, cx| {
        t.words.clear();
        cx.notify();
    });
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::None);
}

#[gpui::test]
fn a_row_newer_than_the_mark_takes_the_words_away(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    report(&t, &[ASKED[0], ASKED[1], ("w", "work")], cx);
    assert_eq!(gap(&t, cx), None);
}

#[gpui::test]
fn the_words_stay_without_a_label_until_the_turn_ends(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    report(&t, &ASKED, cx);
    state(&t, None, false, cx);
    assert!(gap(&t, cx).is_some(), "the label went before the row is here");
    // A thought with no text is drawn and then hidden: the message stands alone again.
    report(&t, &[ASKED[0], ("u2", "user"), ("r", "reasoning")], cx);
    assert_eq!(gap(&t, cx), None);
    report(&t, &ASKED, cx);
    assert!(gap(&t, cx).is_some());
    report(&t, &ASKED[..1], cx);
    assert_eq!(gap(&t, cx), None, "the message was dropped");
    report(&t, &ASKED, cx);
    state(&t, None, true, cx);
    assert_eq!(gap(&t, cx), None, "the turn is over");
    state(&t, words(""), false, cx);
    assert_eq!(gap(&t, cx), None, "a turn with nothing to say has no words of the last one");
}

#[gpui::test]
fn the_row_that_takes_the_words_place_does_not_fade_in(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    report(&t, &[ASKED[0], ASKED[1], ("h", "hooks")], cx);
    report(&t, &[ASKED[0], ("u2", "user"), ("h", "hooks"), ("w", "work")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.row_fade("w", false)), None);
    report(&t, &[ASKED[0], ("u2", "user"), ("h", "hooks"), ("w", "work"), ("a2", "assistant")], cx);
    assert!(t.read_with(cx, |t, _| t.row_fade("a2", false)).is_some(), "a later row arrives as any");
}

#[gpui::test]
fn a_session_at_rest_fades_the_first_row_under_a_message_too(cx: &mut TestAppContext) {
    let t = idle(cx);
    report(&t, &[ASKED[0], ("u2", "user")], cx);
    report(&t, &[ASKED[0], ("u2", "user"), ("w", "work")], cx);
    assert!(t.read_with(cx, |t, _| t.row_fade("w", false)).is_some());
}

#[gpui::test]
fn the_tokens_stand_only_beside_a_thought_at_the_end(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    report(&t, &[ASKED[0], ("r", "reasoning")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.thinking_tokens()).as_deref(), Some("9 thinking tokens"));
    report(&t, &[ASKED[0], ("r", "reasoning"), ("w", "work")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.thinking_tokens()), None);
}

#[gpui::test]
fn a_row_of_an_older_turn_under_the_message_keeps_the_words(cx: &mut TestAppContext) {
    let t = idle(cx);
    work(&t, cx);
    report(&t, &[ASKED[0], ASKED[1], ("late", "old")], cx);
    assert!(gap(&t, cx).is_some());
}

fn worked(key: &str) -> TranscriptRowRecord {
    let group = TranscriptWorkGroup { header: "Worked".into(), ..Default::default() };
    TranscriptRowRecord { group: Some(group), ..row(key, "work") }
}

#[gpui::test]
fn a_new_turn_told_before_its_rows_leaves_the_last_turns_row_still(cx: &mut TestAppContext) {
    let t = idle(cx);
    give(&t, vec![row("u1", "user"), worked("w1")], cx);
    work(&t, cx);
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::None);
    give(&t, vec![row("u1", "user"), worked("w1"), row("u2", "user"), worked("w2")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Row("w2".into()));
}

#[gpui::test]
fn a_pane_first_opened_in_a_turn_lets_its_last_row_wait(cx: &mut TestAppContext) {
    let t = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    work(&t, cx);
    give(&t, vec![row("u1", "user"), worked("w1")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Row("w1".into()));
}
