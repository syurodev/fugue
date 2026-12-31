//! Where the host's words about a turn stand (FUG-711): only between a sent message and the first row that answers it.

use fugue_hostlink::pb::transcript::TranscriptWorkGroup;
use fugue_hostlink::Handle;
use gpui::{Entity, TestAppContext};

use super::*;
use crate::{Shimmer, TranscriptRowRecord};

fn row(key: &str, kind: &str) -> TranscriptRowRecord {
    TranscriptRowRecord { key: key.into(), r#type: kind.into(), item_id: key.into(), ..Default::default() }
}

fn rows(list: &[(&str, &str)]) -> Vec<TranscriptRowRecord> {
    list.iter().map(|(key, kind)| row(key, kind)).collect()
}

fn words(label: &str) -> Option<LiveTurn> {
    Some(LiveTurn { label: label.into(), tokens: "9 thinking tokens".into() })
}

fn report(t: &Entity<Transcript>, list: &[(&str, &str)], cx: &mut TestAppContext) {
    t.update(cx, |t, cx| t.report_rows("s", rows(list), Vec::new(), cx));
}

fn state(t: &Entity<Transcript>, turn: Option<LiveTurn>, cx: &mut TestAppContext) {
    t.update(cx, |t, cx| {
        t.set_turn(false, turn.is_none(), cx);
        t.set_live_turn(turn, cx);
    });
}

fn gap(t: &Entity<Transcript>, cx: &mut TestAppContext) -> Option<String> {
    t.read_with(cx, |t, _| t.gap_words().map(str::to_owned))
}

const BEFORE: [(&str, &str); 2] = [("u1", "user"), ("a1", "assistant")];

/// A session whose last turn has ended.
fn idle(cx: &mut TestAppContext) -> Entity<Transcript> {
    let t = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    report(&t, &BEFORE, cx);
    state(&t, None, cx);
    t
}

#[gpui::test]
fn the_words_wait_for_the_first_row_of_the_turn_and_do_not_come_back(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words("Requesting\u{2026}"), cx);
    assert_eq!(gap(&t, cx), None, "the message has not arrived: nothing stands under the last reply");
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user")], cx);
    assert_eq!(gap(&t, cx).as_deref(), Some("Requesting\u{2026}"));
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Words);

    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("w", "work")], cx);
    assert_eq!(gap(&t, cx), None, "the first row takes their place");
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("w", "work"), ("u3", "user")], cx);
    assert_eq!(gap(&t, cx), None, "a message later in the turn");

    state(&t, None, cx);
    state(&t, words("Requesting\u{2026}"), cx);
    assert!(gap(&t, cx).is_some(), "the next turn has no row yet");
}

#[gpui::test]
fn a_running_row_shimmers_though_the_turn_has_words(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words("Requesting\u{2026}"), cx);
    let group = TranscriptWorkGroup { running: true, header: "Running".into(), ..Default::default() };
    let working = TranscriptRowRecord { group: Some(group), ..row("w", "work") };
    let list = vec![row("u1", "user"), row("a1", "assistant"), row("u2", "user"), working];
    t.update(cx, |t, cx| t.report_rows("s", list, Vec::new(), cx));
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::Row("w".into()));
}

#[gpui::test]
fn a_turn_with_nothing_to_say_has_no_words(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words(""), cx);
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user")], cx);
    assert_eq!(gap(&t, cx), None);
    assert_eq!(t.read_with(cx, |t, _| t.shimmer(false)), Shimmer::None);
}

#[gpui::test]
fn the_start_of_the_turn_is_noted_once(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words("Requesting\u{2026}"), cx);
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("a2", "assistant")], cx);
    // A request comes and is answered: the turn is the same one, and its rows are not taken for older ones.
    t.update(cx, |t, cx| t.set_turn(true, false, cx));
    t.update(cx, |t, cx| t.set_turn(false, false, cx));
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("a2", "assistant"), ("u3", "user")], cx);
    assert_eq!(gap(&t, cx), None);
}

#[gpui::test]
fn a_turn_that_follows_one_that_is_over_has_words_though_idle_was_never_seen(cx: &mut TestAppContext) {
    // No rows are held when the turn is first seen to work, and the session is not seen idle again.
    let t = cx.new(|cx| Transcript::live(Handle::closed(), cx));
    state(&t, None, cx);
    state(&t, words("Requesting\u{2026}"), cx);
    let over = TranscriptRowRecord { footer: "model \u{b7} 12s".into(), ..row("a1", "assistant") };
    let list = vec![row("u1", "user"), over, row("u2", "user")];
    t.update(cx, |t, cx| t.report_rows("s", list, Vec::new(), cx));
    assert!(gap(&t, cx).is_some(), "the last answer is of a turn that is over");
}

#[gpui::test]
fn the_row_that_takes_the_words_place_does_not_fade_in(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words("Requesting\u{2026}"), cx);
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user")], cx);
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("w", "work")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.row_fade("w", false)), None);
    report(&t, &[BEFORE[0], BEFORE[1], ("u2", "user"), ("w", "work"), ("a2", "assistant")], cx);
    assert!(t.read_with(cx, |t, _| t.row_fade("a2", false)).is_some(), "a later row arrives as any");
}

#[gpui::test]
fn the_tokens_stand_only_beside_a_thought_at_the_end(cx: &mut TestAppContext) {
    let t = idle(cx);
    state(&t, words("Requesting\u{2026}"), cx);
    report(&t, &[BEFORE[0], ("r", "reasoning")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.thinking_tokens()).as_deref(), Some("9 thinking tokens"));
    report(&t, &[BEFORE[0], ("r", "reasoning"), ("w", "work")], cx);
    assert_eq!(t.read_with(cx, |t, _| t.thinking_tokens()), None);
}
