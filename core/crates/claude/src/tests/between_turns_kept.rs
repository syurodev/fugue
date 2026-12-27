//! What is not shown, not kept or pushed out of what waits for a turn (FUG-674).

use std::borrow::Cow;
use std::sync::Arc;

use fugue_transcript::{Kind, Redactor};
use serde_json::json;

use super::between_turns::{answer, boundary, ended, feed, held, result, retry, status, synthetic, system, text, FRAME, NEXT};
use super::normalizer;
use crate::Normalizer;

#[test]
fn a_synthetic_frame_not_shown_is_named_in_one_line_a_turn() {
    let frame = |origin: &str| {
        let mut frame = synthetic("s", "SECRET words");
        frame["origin"] = json!({"kind":origin,"note":"SECRET"});
        frame["isMeta"] = json!(true);
        frame["priority"] = json!("SECRET");
        frame["a field of words"] = json!(1);
        frame["x".repeat(41).as_str()] = json!(1);
        frame
    };
    let lines = |n: &mut Normalizer, origin: &str| feed(n, &frame(origin)).diagnostics;
    let line = |origin: &str| format!("vendor frame not shown kind=user origin={origin} flags=isMeta,priority");
    let mut n = ended();
    assert_eq!(lines(&mut n, "Secret"), [line("other")]);
    assert_eq!(lines(&mut n, "task-notification"), [line("task-notification")]);
    assert!(lines(&mut n, "task-notification").is_empty(), "once");
    // What a background subagent reports in auto mode, very likely.
    assert_eq!(lines(&mut n, "peer"), [line("peer")]);
    assert!(lines(&mut n, "SECRET words").is_empty(), "the same kind");
    assert_eq!(lines(&mut n, ""), [line("none")]);
    n.begin_turn("turn-2");
    feed(&mut n, &result());
    assert_eq!(lines(&mut n, "SECRET words"), [line("other")]);
}

#[test]
fn no_text_waits_or_is_remembered_while_the_vault_is_locked() {
    let dropped = "vendor item dropped kind=notice reason=vault_locked";
    let hook = system("hook_response", "h", json!({"hook_id":"h","output":"SECRET output"}));
    let banner = system("notification", "n", json!({"text":"SECRET banner"}));
    let window = json!({"utilization":0.5,"resetsAt":1_900_000_000,"status":"allowed"});
    let limit = json!({"type":"rate_limit_event","uuid":"l","rate_limit_info":{"unifiedWindows":{"five_hour":window}}});
    let mut n = ended();
    for frame in [&hook, &banner, &limit, &boundary(), &synthetic("s", "SECRET summary")] {
        held(&mut n, frame);
    }
    n.hold_text(false);
    assert_eq!(n.held()[0], 0);
    assert!(n.remembered_compaction().is_none(), "{:?}", n.remembered_compaction());
    // What arrives now is not kept either; the line is given once.
    let mut lines = Vec::new();
    for frame in [&banner, &hook, &retry("a")] {
        let observation = feed(&mut n, frame);
        assert!(observation.records.is_empty());
        lines.extend(observation.diagnostics);
    }
    assert_eq!(lines, [dropped]);
    n.hold_text(true);
    n.begin_turn("turn-2");
    let released = feed(&mut n, &system("status", "q", json!({"status":"requesting"}))).records;
    assert_eq!(released.iter().map(|item| item.kind).collect::<Vec<_>>(), [Kind::Quota]);

    // In a turn the host drops the text; here only the headline is remembered.
    feed(&mut n, &boundary());
    feed(&mut n, &synthetic("s2", "SECRET summary"));
    n.hold_text(false);
    assert_eq!(n.remembered_compaction(), Some("Context compacted (5 tokens before)"));
}

#[test]
fn an_item_pushed_out_is_made_anew_by_its_repeat() {
    let mut n = ended();
    let repeated = [status("c"), retry("a"), system("something_new", "u", json!({}))];
    let flood = |n: &mut Normalizer| {
        (0..300).for_each(|i| drop(feed(n, &system("notification", &format!("n{i}"), json!({"text":"banner"})))));
    };
    repeated.iter().for_each(|frame| held(&mut n, frame));
    flood(&mut n);
    repeated.iter().for_each(|frame| held(&mut n, frame));
    let said: Vec<_> =
        feed(&mut n, &answer()).records.iter().map(text).filter(|text| *text != "banner" && !text.is_empty()).map(str::to_owned).collect();
    assert_eq!(said, ["compacting", "Claude is retrying the request (HTTP 529)", "system/something_new"]);

    // The compaction row likewise: a summary that comes after the flood has its own.
    let mut n = ended();
    held(&mut n, &boundary());
    flood(&mut n);
    held(&mut n, &synthetic("s", "the summary"));
    let records = feed(&mut n, &answer()).records;
    assert!(records.iter().any(|item| text(item).ends_with("the summary")), "{records:?}");
}

#[test]
fn a_loss_is_told_again_after_a_turn() {
    let mut n = ended();
    let told = |n: &mut Normalizer| -> usize {
        (0..300).map(|i| feed(n, &system("notification", &format!("n{i}"), json!({"text":"banner"}))).records.len()).sum()
    };
    assert_eq!(told(&mut n), 1);
    feed(&mut n, &answer());
    feed(&mut n, &result());
    assert_eq!(told(&mut n), 1);
}

#[test]
fn a_subagents_stream_does_not_say_that_the_cli_is_at_work() {
    let call = json!({"type":"assistant","uuid":FRAME,"message":{"id":"msg-1","content":[
        {"type":"tool_use","id":"t1","name":"Agent","input":{}}]}});
    let nested = json!({"type":"stream_event","uuid":"e","parent_tool_use_id":"t1","api_message_id":"msg-2",
        "event":{"type":"message_start","message":{}}});
    let mut n = normalizer();
    feed(&mut n, &call);
    held(&mut n, &nested);
    assert_eq!(feed(&mut n, &answer()).records[0].turn_id, "");
}

#[test]
fn a_compaction_is_forgotten_when_its_turn_ends() {
    let mut n = normalizer();
    n.begin_turn("turn-1");
    feed(&mut n, &boundary());
    feed(&mut n, &synthetic("s", "the summary"));
    assert!(n.remembered_compaction().is_some());
    feed(&mut n, &result());
    assert_eq!(n.remembered_compaction(), None);
}

#[test]
fn a_notice_of_an_unanswered_answer_waits_as_every_other() {
    let mut n = ended();
    let observation = n.unacknowledged_answer("r1");
    assert!(observation.records.is_empty(), "{observation:?}");
    let records = feed(&mut n, &answer()).records;
    assert_eq!((records[0].id.as_str(), records[0].turn_id.as_str()), ("notice-unacknowledged-r1", NEXT));
}

struct Hush;

impl Redactor for Hush {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text.contains("hush") {
            Cow::Owned(text.replace("hush", "***"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

#[test]
fn a_line_about_a_frame_is_masked() {
    let mut n = Normalizer::new("session-1", Arc::new(Hush));
    let mut frame = synthetic("s", "words");
    frame["hush"] = json!(true);
    assert_eq!(feed(&mut n, &frame).diagnostics, ["vendor frame not shown kind=user origin=none flags=***"]);
}

#[test]
fn the_lines_about_frames_are_bounded() {
    let mut n = ended();
    let mut frame = synthetic("s", "words");
    (0..30).for_each(|i| frame[format!("f{i:02}").as_str()] = json!(true));
    let names: Vec<_> = (0..16).map(|i| format!("f{i:02}")).collect();
    let line = format!("vendor frame not shown kind=user origin=none flags={}", names.join(","));
    assert_eq!(feed(&mut n, &frame).diagnostics, [line]);
    let said: usize = (0..30)
        .map(|i| {
            frame["origin"] = json!({"kind":format!("k{i}")});
            feed(&mut n, &frame).diagnostics.len()
        })
        .sum();
    assert_eq!(said, 15);
}
