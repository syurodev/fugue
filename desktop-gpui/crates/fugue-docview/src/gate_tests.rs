//! What a message is judged to be, by the counts and by the read behind them.

use gpui::{prelude::*, ElementId, Entity, SharedString, TestAppContext};

use crate::depth::{self, counted, EMPHASIS, PARSES};
use crate::gate_draw_tests::{around, nested, overflowing, slow, WRITTEN};
use crate::judged::{self, Judged};
use crate::linking::tests::{answer_one, asked, holding};
use crate::parts::View;

fn drawn(parts: Option<Vec<View>>, source: &str) -> String {
    match parts {
        None => source.to_owned(),
        Some(parts) => parts.iter().filter_map(View::text).map(SharedString::to_string).collect(),
    }
}

/// One row, as `MdBlocks` draws it, with a state of its own that stands for it while it is shown.
#[derive(Default)]
struct Row(Judged, Option<Entity<()>>);

impl Row {
    fn shown(&mut self, raw: &str, text: &str, settled: bool, cx: &mut TestAppContext) -> String {
        let (raw, source) = (SharedString::from(raw.to_owned()), SharedString::from(text.to_owned()));
        let state = self.1.get_or_insert_with(|| cx.update(|cx| cx.new(|_| ()))).downgrade();
        let id = ElementId::from("row");
        let parts = cx.update(|cx| self.0.parts(&judged::Row { id: &id, holder: state.into() }, &raw, &source, settled, cx));
        drawn(parts, text)
    }

    /// A message that is still growing.
    fn growing(&mut self, text: &str, cx: &mut TestAppContext) -> String {
        self.shown(text, text, false, cx)
    }
}

/// What a whole message comes to when every read it asks for is done.
fn refused(text: &str, cx: &mut TestAppContext) -> bool {
    let mut row = Row::default();
    let mut shown = row.shown(text, text, true, cx);
    while row.0.waiting {
        answer_one(cx);
        shown = row.shown(text, text, true, cx);
    }
    shown.contains(WRITTEN)
}

/// Shown as a block of what is written, with no word of why: its answer is still to come.
fn waits(shown: &str) -> bool {
    shown.starts_with("```")
}

/// Drawn as Markdown.
fn formatted(shown: &str) -> bool {
    !waits(shown) && !shown.contains(WRITTEN)
}

/// Some 3 KiB that the counts cannot pass, too much to read where it is drawn.
pub(crate) fn generics() -> String {
    format!("{}\n", "- a `Vec<T>` of the list\n".repeat(120))
}

#[gpui::test]
fn a_hostile_message_is_shown_as_written(cx: &mut TestAppContext) {
    holding(cx);
    for (at, text) in overflowing().iter().enumerate() {
        assert!(refused(text, cx), "overflowing {at}");
    }
    PARSES.set(0);
    for (at, text) in slow().iter().enumerate() {
        assert!(refused(text, cx), "slow {at}");
    }
    assert_eq!((PARSES.get(), asked()), (0, 0), "a slow text is refused by the counts alone");
}

#[gpui::test]
fn an_ordinary_answer_is_not_read_to_be_judged(cx: &mut TestAppContext) {
    holding(cx);
    let block = "## A `Vec<T>` of *one* [file](a.rs) or **two**\r\n\r\n- [x] the_long_name_of_it <br>\r\n- a * b\r\n\r\n";
    let answer = format!("{}```rust\nfn f(v: Vec<u8>) {{ a[0] = [1]; }}\n```\n", block.repeat(300));
    PARSES.set(0);
    let shown = Row::default().growing(&answer, cx);
    assert!(formatted(&shown));
    // Only the split at the fence: no part of it is asked about.
    assert_eq!((PARSES.get(), asked()), (0, 0));
    assert_eq!(counted(block), Some(true));
    // Marks count where there is a bracket, wherever they stand, and an empty line ends the count.
    let many = "a*b ".repeat(EMPHASIS + 1);
    assert_eq!(counted(&many), Some(true));
    assert_eq!(counted(&format!("{many}[")), None);
    assert_eq!(counted(&format!("[\r\n{many}")), None);
    assert_eq!(counted(&format!("[\n\n{many}")), Some(true));
    assert_eq!(counted(&format!("[{}", "a*b ".repeat(EMPHASIS))), Some(true));
}

#[gpui::test]
fn a_long_list_of_bold_links_is_read_and_drawn(cx: &mut TestAppContext) {
    holding(cx);
    let list = "- [**name**](a.rs): **what** it does\n".repeat(400);
    assert_eq!(counted(&list), None);
    assert!(!refused(&list, cx));
    assert!(!refused(&format!("![{}](u)", nested(EMPHASIS / 2)), cx), "an image of few marks");
}

#[gpui::test]
fn a_small_doubtful_text_is_read_at_once_and_once(cx: &mut TestAppContext) {
    holding(cx);
    let text = "- a `Vec<T>`".repeat(40);
    assert_eq!(counted(&text), None);
    let mut row = Row::default();
    PARSES.set(0);
    assert!(formatted(&row.growing(&text, cx)));
    let read = PARSES.get();
    assert!(read > 0);
    assert!(formatted(&row.growing(&text, cx)));
    assert_eq!((PARSES.get(), asked()), (read, 0), "the same text is not read again");
}

#[gpui::test]
fn a_larger_doubtful_text_is_written_until_it_is_read_behind(cx: &mut TestAppContext) {
    holding(cx);
    let (text, mut row) = (generics(), Row::default());
    PARSES.set(0);
    assert!(waits(&row.shown(&text, &text, true, cx)));
    assert!(waits(&row.shown(&text, &text, true, cx)));
    assert_eq!((PARSES.get(), asked()), (0, 1), "not read here, and asked once");
    assert!(row.0.waiting);
    answer_one(cx);
    assert!(formatted(&row.shown(&text, &text, true, cx)));
    assert!(!row.0.waiting);
}

#[gpui::test]
fn a_text_that_grows_keeps_its_verdict_while_it_is_read(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    row.growing(&text, cx);
    answer_one(cx);
    assert!(formatted(&row.growing(&text, cx)));
    for _ in 0..3 {
        text.push_str("- one more `Vec<T>`\n");
        assert!(formatted(&row.growing(&text, cx)), "no flicker");
    }
    // The first of them is read; the row has grown past the next before it was.
    answer_one(cx);
    assert!(formatted(&row.growing(&text, cx)));
    // Only its links changed: what was said of it stands.
    let links = text.replacen("`Vec<T>`", "[`Vec<T>`](x:0)", 1);
    assert!(formatted(&row.shown(&text, &links, true, cx)));
    // Much new HTML is not drawn on an old word.
    let deep = format!("{text}{}", "<div>".repeat(20));
    assert_eq!(counted(&deep), None);
    assert!(waits(&row.growing(&deep, cx)));
    // Nor on much new emphasis: a few levels stand, many do not.
    let few = format!("{text}{}", nested(EMPHASIS / 8));
    assert!(formatted(&row.growing(&few, cx)));
    let many = format!("{text}{}", nested(EMPHASIS / 8 + 1));
    assert!(waits(&row.growing(&many, cx)));
}

#[gpui::test]
fn one_chunk_does_not_carry_a_deep_text_in_on_an_old_verdict(cx: &mut TestAppContext) {
    let deep = [format!("[{}](u)", nested(3000)), "[".repeat(EMPHASIS / 4 + 1), format!("{}x", "- ".repeat(12))];
    for chunk in deep {
        holding(cx);
        let (text, mut row) = (generics(), Row::default());
        row.growing(&text, cx);
        answer_one(cx);
        assert!(formatted(&row.growing(&text, cx)));
        let shown = row.growing(&format!("{text}\n{chunk}"), cx);
        assert!(!formatted(&shown), "{}", &chunk[..8]);
    }
}

#[gpui::test]
fn html_is_judged_by_its_depth_and_not_by_its_tags(cx: &mut TestAppContext) {
    holding(cx);
    let table = |rows, cells| format!("<table>\n{}</table>", format!("<tr>{}</tr>\n", "<td>a</td>".repeat(cells)).repeat(rows));
    let keys = "press <kbd>a</kbd>+<kbd>b</kbd> ".repeat(20);
    for text in [table(7, 3), table(40, 10), keys] {
        assert!(depth::drawable(&text), "as a document: {}", &text[..12]);
        assert!(!refused(&text, cx), "as a message: {}", &text[..12]);
    }
    let deep = [
        around("<table><tr><td>", "</td></tr></table>", 12),
        around("<ul><li>", "</li></ul>", 17),
        around("<div><span>", "</span></div>", 17),
        format!("a {}", around("<span>", "</span>", 40)),
    ];
    for text in deep {
        assert!(!depth::drawable(&text), "as a document: {}", &text[..12]);
        assert!(refused(&text, cx), "as a message: {}", &text[..12]);
    }
}

#[gpui::test]
fn a_tight_list_after_a_bracket_that_closes_nothing_stays_formatted(cx: &mut TestAppContext) {
    holding(cx);
    for start in ["\\[x\\]", "[`a[0]`](a.rs)"] {
        let text = format!("{start}\n{}", "- **name** of it\n".repeat(150));
        assert!(!refused(&text, cx), "{start}");
    }
}

#[test]
fn only_html_that_starts_a_line_joins_the_blocks_after_it() {
    let generics = "A `Vec<T>` here.\n\n".repeat(40);
    for harmless in ["List<?> and `<!-- a -->`", "of `<?xml`"] {
        assert_eq!(counted(&format!("{harmless}\n\n{generics}")), Some(true), "{harmless}");
    }
    for start in ["<!-- a", "  <?x", "> - <pre>", "1. <script", "[^a]: <style>"] {
        assert_eq!(counted(&format!("{start}\n\n{generics}")), None, "{start}");
    }
}

#[gpui::test]
fn a_text_the_counts_refuse_is_written_whatever_was_said_before(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    row.growing(&text, cx);
    answer_one(cx);
    row.growing(&text, cx);
    text.push_str(&format!("{}x", "> ".repeat(200)));
    assert!(row.growing(&text, cx).contains(WRITTEN));
}

#[gpui::test]
fn a_verdict_read_late_is_taken_by_the_row_that_has_grown(cx: &mut TestAppContext) {
    holding(cx);
    let (mut text, mut row) = (generics(), Row::default());
    assert!(waits(&row.growing(&text, cx)));
    text.push_str("- more\n");
    assert!(waits(&row.growing(&text, cx)));
    answer_one(cx);
    assert!(formatted(&row.growing(&text, cx)), "from the text it grew from");
}

#[gpui::test]
fn a_refused_text_is_asked_again_only_when_it_is_whole(cx: &mut TestAppContext) {
    holding(cx);
    let mut text = around("<div>", "</div>", 40);
    let mut row = Row::default();
    assert!(row.growing(&text, cx).contains(WRITTEN));
    PARSES.set(0);
    for _ in 0..3 {
        text.push_str(" more");
        assert!(row.growing(&text, cx).contains(WRITTEN));
    }
    assert_eq!((PARSES.get(), asked()), (0, 0));
    assert!(row.shown(&text, &text, true, cx).contains(WRITTEN));
    assert!(PARSES.get() > 0, "the whole text is read");
}

#[gpui::test]
fn a_text_queued_for_a_row_that_is_gone_is_not_read(cx: &mut TestAppContext) {
    holding(cx);
    // Both readers are taken.
    let mut busy = [Row::default(), Row::default()];
    for (row, words) in busy.iter_mut().zip(["x\n", "y\n"]) {
        row.growing(&format!("{words}{}", generics()), cx);
    }
    let text = generics();
    let mut gone = Row::default();
    gone.shown("z", &text, false, cx);
    assert_eq!(asked(), 2);
    drop(gone);
    cx.update(|_| {});
    answer_one(cx);
    assert_eq!(asked(), 1, "nothing is read for it");
}

#[gpui::test]
fn a_bare_return_does_not_hide_a_text_in_a_fence(cx: &mut TestAppContext) {
    holding(cx);
    assert!(refused(&format!("```\r```\r\r{}", around("<div>", "</div>", 2400)), cx));
}
