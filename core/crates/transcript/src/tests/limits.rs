//! Each bound and rule at its edge, so that moving one is noticed: the annotation caps, the depth,
//! size and byte limits of a detail, terminal escapes, the case mapping and the head of a cut group.

use std::collections::HashMap;

use crate::annotate::annotate_text;
use crate::detail::*;
use crate::item::Kind;
use crate::row::*;
use crate::subagent::extract_subagents;

fn tool(name: &str, status: &str) -> RowItem {
    let mut item = RowItem { id: "i1".into(), turn_id: "t1".into(), kind: Kind::ToolCall, ..RowItem::default() };
    item.meta.tool = name.into();
    item.meta.status = status.into();
    item
}

fn detail(item: &RowItem, text: &[u8], full: bool) -> Detail {
    let source = DetailSource { item, vendor: "claude", text, input: b"", full, now: None, redactor: None, budget: 0 };
    build_detail(&source).unwrap()
}

/// The bound of `annotate_text`, in bytes.
const READ: usize = 256 << 10;

#[test]
fn every_kind_of_annotation_is_capped() {
    let many = |write: fn(usize) -> String| (0..200).map(write).collect::<String>();
    let links = many(|i| format!("https://example.com/{i} "));
    let images = many(|i| format!("![i](https://example.com/{i}.png) "));
    let refs = many(|i| format!("`d/f{i}.go` "));
    let found = annotate_text(&(links + &images + &refs), false).unwrap();
    assert_eq!((found.links.len(), found.images.len(), found.file_refs.len(), found.truncated), (64, 32, 128, true));
}

#[test]
fn only_the_first_part_of_a_long_message_is_read() {
    let target = "https://example.com/a";
    let fits = "x".repeat(READ - target.len() - 1) + " " + target;
    let found = annotate_text(&fits, false).unwrap();
    assert_eq!((found.links[0].url.as_str(), found.truncated), (target, false));

    let past = "x".repeat(READ) + " https://past.example.com/ `a/b.go`";
    let found = annotate_text(&past, false).unwrap();
    assert!(found.truncated && found.links.is_empty() && found.file_refs.is_empty());

    // The cut falls inside the last character: what is left of the address must not name a host.
    let host = "https://example.com";
    let split = "x".repeat(READ - host.len() - 2) + " " + host + "\u{e9} tail";
    let found = annotate_text(&split, false).unwrap();
    assert!(found.truncated);
    assert_eq!(found.links[0].url, format!("{host}\u{fffd}"));
    assert!(!found.links[0].public_https);
}

fn nested(depth: usize) -> String {
    "[".repeat(depth) + &"]".repeat(depth)
}

#[test]
fn json_nests_at_most_sixty_four_deep() {
    assert!(pretty_json(&nested(64)).is_some());
    assert!(pretty_json(&nested(65)).is_none());
    let item = tool("mcp__a__b", "succeeded");
    assert!(detail(&item, nested(64).as_bytes(), true).json.is_some());
    assert!(detail(&item, nested(65).as_bytes(), true).json.is_none());
}

#[test]
fn indented_json_is_at_most_a_mebibyte() {
    // `[1,…,1]` of n + 1 numbers indents to 5n + 7 bytes.
    let numbers = |n: usize| format!("[{}1]", "1,".repeat(n));
    let most = ((1 << 20) - 7) / 5;
    let shown = pretty_json(&numbers(most)).unwrap();
    assert!(shown.len() == 5 * most + 7 && shown.len() <= 1 << 20);
    assert!(pretty_json(&numbers(most + 1)).is_none());
}

#[test]
fn a_full_read_takes_a_mebibyte() {
    let item = tool("Unknown", "succeeded");
    let below = detail(&item, "a".repeat((1 << 20) - 1).as_bytes(), true);
    assert_eq!((below.text.unwrap().text.len(), below.cut.map(|cut| cut.omitted_bytes)), ((1 << 20) - 1, None));
    let above = detail(&item, "a".repeat((1 << 20) + 1).as_bytes(), true);
    assert_eq!((above.text.unwrap().text.len(), above.cut.map(|cut| cut.omitted_bytes)), (1 << 20, Some(1)));
}

/// Each empty hunk of a diff costs far more on the wire than in the text, so a full read of many
/// passes the backstop of eight mebibytes and reads as text.
#[test]
fn a_response_over_the_backstop_reads_as_text() {
    let item = tool("Edit", "succeeded");
    let hunks = |count: usize| "@@ -1 +1 @@\n".repeat(count);
    let below = detail(&item, hunks(80_000).as_bytes(), true);
    assert!(below.diff.is_some() && below.size() <= 8 << 20, "{}", below.size());
    let above = detail(&item, hunks(87_000).as_bytes(), true);
    assert!(above.diff.is_none() && above.text.is_some());
    assert!(above.cut.unwrap().note.starts_with("This result is too large"));
}

#[test]
fn the_numbers_of_an_extended_colour_are_not_codes() {
    for input in ["\u{1b}[38;2;1;2;31mx", "\u{1b}[38;5;31mx", "\u{1b}[48;2;31;32;33mx"] {
        let shown = strip_ansi(input);
        assert_eq!((shown.text.as_str(), shown.spans.len()), ("x", 0), "{input:?}");
    }
}

#[test]
fn a_terminal_output_keeps_twenty_thousand_spans() {
    let shown = strip_ansi(&"\u{1b}[31ma\u{1b}[32mb".repeat(10_001));
    assert_eq!((shown.text.len(), shown.spans.len()), (20_002, 20_000));
}

#[test]
fn a_raw_control_byte_in_a_string_is_not_json() {
    let value = "{\"a\":\"x\u{1}y\"}";
    assert!(pretty_json(value).is_none());
    assert!(parse_tabular(&format!("[{value}]"), 10).is_none());
}

#[test]
fn a_run_of_bad_bytes_reads_as_one_mark() {
    let shown = detail(&tool("Unknown", "succeeded"), b"a\xff\xfeb", false);
    assert_eq!(shown.text.unwrap().text, "a\u{fffd}b");
}

#[test]
fn the_capital_dotted_i_lowers_to_i() {
    assert_eq!(inspect_row(&tool("L\u{130}ST_D\u{130}R", "succeeded")).verb, inspect_row(&tool("list_dir", "succeeded")).verb);
    assert!(parse_mcp_error("mcp__a__b", "FA\u{130}LED", "no").is_some());
}

#[test]
fn the_initial_of_a_subagent_is_a_one_character_capital() {
    for (title, initial) in [("\u{1fb3}rm", "\u{1fbc}"), ("\u{1f80}rm", "\u{1f88}")] {
        let item = RowItem {
            id: "s".into(),
            kind: Kind::Subagent,
            view: RowView { title: title.into(), ..RowView::default() },
            ..RowItem::default()
        };
        assert_eq!(extract_subagents(std::slice::from_ref(&item), 0).runs[0].avatar.initial, initial);
    }
}

/// One item of a turn a window cut in two, with the metadata the head walk reads.
fn cut_item(id: &str, kind: Kind, task: &str, code: &str) -> RowItem {
    let mut item = RowItem { id: id.into(), turn_id: "turn-a".into(), kind, ..RowItem::default() };
    if matches!(kind, Kind::ToolCall | Kind::Command) {
        item.meta.tool = "Bash".into();
        item.meta.status = "succeeded".into();
    }
    item.meta.task_id = task.into();
    item.meta.code = code.into();
    item
}

fn work(id: &str) -> RowItem {
    cut_item(id, Kind::ToolCall, "", "")
}

fn said(id: &str, kind: Kind) -> RowItem {
    cut_item(id, kind, "", "")
}

fn head_of(older: Vec<RowItem>, known: &[(&str, &str)]) -> String {
    let known_parents: HashMap<String, String> = known.iter().map(|&(task, parent)| (task.into(), parent.into())).collect();
    let options = ProjectOptions { partial_turn: true, older, known_parents, ..ProjectOptions::default() };
    project(&[work("w-in")], &options).rows[0].key.clone()
}

/// The Go host's `TestCutHeadWalksBackThroughTheRunOfOneGroup`.
#[test]
fn the_head_of_a_cut_group_is_found_in_the_older_items() {
    let message = || said("as", Kind::AssistantMessage);
    let thought = || said("th", Kind::Reasoning);
    let prompt = || said("u1", Kind::UserMessage);
    for (name, older, head) in [
        ("nothing before the window", vec![], "w-in"),
        ("a message ends the walk at once", vec![message()], "w-in"),
        (
            "work and thoughts back to a message",
            vec![prompt(), work("w0"), thought(), work("w1"), said("us", Kind::Usage), cut_item("w2", Kind::Command, "", "")],
            "w0",
        ),
        ("a thought before the first work item is not the head", vec![prompt(), thought(), work("w1")], "w1"),
        ("a message between two runs cuts the earlier one off", vec![work("w0"), message(), work("w1")], "w1"),
    ] {
        assert_eq!(head_of(older, &[]), format!("work:{head}"), "{name}");
    }
}

/// The Go host's `TestCutHeadUsesTheBuildersSkipRules`.
#[test]
fn the_head_walk_skips_what_the_rows_skip() {
    let nested = || cut_item("w0", Kind::ToolCall, "task-1", "");
    let note = |task| cut_item("note", Kind::Notice, task, "x");
    let known: &[(&str, &str)] = &[("task-1", "sa-out")];
    for (name, older, known, head) in [
        ("a child of a known parent outside the window is no head", vec![work("w1"), nested()], known, "w1"),
        ("a child with no known parent is plain work", vec![work("w1"), nested()], &[], "w1"),
        ("a notice with a task id does not end the walk", vec![work("w1"), note("task-1"), work("w2")], known, "w1"),
        ("a plain notice ends the walk", vec![work("w1"), note(""), work("w2")], known, "w2"),
    ] {
        assert_eq!(head_of(older, known), format!("work:{head}"), "{name}");
    }
}

/// Older thoughts are left out of the head walk. In a compaction turn a run of hooks alone stands as
/// quiet rows, not as a group, and a thought between them must not turn it into one.
#[test]
fn an_older_thought_does_not_group_the_hooks_of_a_compaction_turn() {
    let hook = |id| cut_item(id, Kind::Notice, "", "hook");
    let older = vec![cut_item("c", Kind::Notice, "", "compacted"), hook("w0"), said("th", Kind::Reasoning)];
    let options = ProjectOptions { partial_turn: true, older, ..ProjectOptions::default() };
    assert_eq!(project(&[hook("w-in")], &options).rows[0].key, "work:w-in");
}
