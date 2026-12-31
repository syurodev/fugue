//! What a message is judged to be, by the counts and by the read behind them.

use gpui::{prelude::*, ElementId, Entity, SharedString, TestAppContext};

use crate::depth::{self, counted, EMPHASIS, MARKS_READ, PARSES};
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
struct Row(Judged, Option<Entity<()>>, Option<(SharedString, bool)>);

impl Row {
    fn shown(&mut self, text: &str, settled: bool, cx: &mut TestAppContext) -> String {
        let source = SharedString::from(text.to_owned());
        // As `Split::refresh` does.
        if self.2.replace((source.clone(), settled)) != Some((source.clone(), settled)) {
            self.0.forget();
        }
        let state = self.1.get_or_insert_with(|| cx.update(|cx| cx.new(|_| ()))).downgrade();
        let id = ElementId::from("row");
        let parts = cx.update(|cx| self.0.parts(&judged::Row { id: &id, holder: state.into() }, &source, settled, cx));
        drawn(parts, text)
    }

    /// A message that is still growing.
    fn growing(&mut self, text: &str, cx: &mut TestAppContext) -> String {
        self.shown(text, false, cx)
    }
}

/// What a whole message comes to when every read it asks for is done.
fn refused(text: &str, cx: &mut TestAppContext) -> bool {
    let mut row = Row::default();
    let mut shown = row.shown(text, true, cx);
    while row.0.waiting {
        answer_one(cx);
        shown = row.shown(text, true, cx);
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
fn a_doubtful_text_is_written_while_it_grows_and_read_once_when_whole(cx: &mut TestAppContext) {
    holding(cx);
    let text = "- a `Vec<T>`".repeat(40);
    assert_eq!(counted(&text), None);
    let mut row = Row::default();
    PARSES.set(0);
    for end in [text.len() - 12, text.len()] {
        assert!(waits(&row.growing(&text[..end], cx)));
    }
    assert_eq!((PARSES.get(), asked(), row.0.waiting), (0, 0, false), "not read while it grows");
    // Small enough to read where it is drawn.
    assert!(formatted(&row.shown(&text, true, cx)));
    let read = PARSES.get();
    assert!(read > 0);
    assert!(formatted(&row.shown(&text, true, cx)));
    assert_eq!((PARSES.get(), asked()), (read, 0), "the same text is not read again");
    // A text that replaces it is read anew, whatever was said of the one before.
    assert!(row.shown(&format!("{text}\n\n{}", around("<div>", "</div>", 40)), true, cx).contains(WRITTEN));
}

/// One code span, which passes the read, and what then makes a table of it: the span is cut at its `|` and the link
/// with emphasis inside it is live, though no tag, mark, `[` or container is new.
pub(crate) fn split_span(deep: usize) -> [String; 2] {
    [format!("|`x|[{}](u)`|", nested(deep)), "\n|-|-|\n".to_owned()]
}

#[gpui::test]
fn a_span_that_a_later_line_splits_is_never_drawn_on_an_old_word(cx: &mut TestAppContext) {
    holding(cx);
    let [span, rule] = split_span(3000);
    for chunks in [[&span, &rule], [&rule, &span]] {
        let mut row = Row::default();
        let text = format!("{}{}", chunks[0], chunks[1]);
        row.growing(chunks[0], cx);
        let shown = row.growing(&text, cx);
        assert!(waits(&shown), "written, with no notice: {shown:.60}");
    }
    // The span alone is harmless when it is read; with the line behind it, it is not.
    assert!(!refused(&span, cx));
    assert!(refused(&format!("{span}{rule}"), cx));
}

#[gpui::test]
fn a_block_of_html_is_judged_by_its_tags_and_a_line_of_tags_is_left_to_the_view(cx: &mut TestAppContext) {
    holding(cx);
    let table = |rows| format!("<table>\n{}</table>", "<tr><td>a</td><td>b</td></tr>\n".repeat(rows));
    let keys = "press <kbd>a</kbd>+<kbd>b</kbd> ".repeat(20);
    for text in [table(7), keys] {
        assert!(depth::drawable(&text), "as a document: {}", &text[..12]);
        assert!(!refused(&text, cx), "as a message: {}", &text[..12]);
    }
    // More tags than a block is read with: a known limit.
    assert!(!depth::drawable(&table(11)));
    assert!(refused(&table(11), cx));
}

#[gpui::test]
fn a_tight_list_after_a_bracket_that_closes_nothing_stays_formatted(cx: &mut TestAppContext) {
    holding(cx);
    for start in ["\\[x\\]", "[`a[0]`](a.rs)"] {
        let text = format!("{start}\n{}", "- **name** of it\n".repeat(150));
        assert!(!refused(&text, cx), "{start}");
    }
}

#[gpui::test]
fn html_that_is_not_plain_or_would_read_back_otherwise_is_written(cx: &mut TestAppContext) {
    holding(cx);
    let hidden = "&lt;div&gt;".repeat(2000);
    let hostile = [
        format!("Result:\n\n<div><math><style>{hidden}"),
        format!("<div><svg><script>{hidden}</script></svg>"),
        "<div><math><style><![CDATA[<div><div>]]></style></math></div>".into(),
        // Ends the minifier leaves out, which read back deeper than written: held by the count of tags.
        format!("<div>{}</div>", "<span><li></li></span><span><dd></dd></span>".repeat(200)),
        "<div><svg><style><![CDATA[<div><div>]]></style></svg></div>".into(),
        "a <!-- x --!><math><style>&lt;div&gt; --> b".into(),
        "\u{feff}<div><math><style>&lt;div&gt;".into(),
        "[^a\\]:]: <div><math><style>&lt;div&gt;".into(),
    ];
    for text in hostile {
        assert_ne!(counted(&text), Some(true), "asked or refused: {:.40}", text);
        assert!(refused(&text, cx), "{:.40}", text);
    }
}

/// Names that are not plain are refused by the read, which only a text with much else in it, or a document, is given.
#[test]
fn a_piece_of_several_tags_with_another_than_a_plain_element_is_not_drawn_from_a_document() {
    for text in ["<div><iframe>x</iframe></div>", "<div><template><p>kept aside</p></template>", "<div>\nUse <your-name> here"] {
        assert!(!depth::drawable(text), "{text}");
    }
}

#[gpui::test]
fn the_html_of_an_ordinary_answer_or_readme_is_drawn(cx: &mut TestAppContext) {
    holding(cx);
    // In a line of text a name that means nothing is dropped by the view, as ever.
    for text in ["a Vec<T> of <your-name>, then <math>, <style> and <template> in words", "List<?> and <T>"] {
        assert!(!refused(text, cx), "{text}");
    }
    assert_eq!(counted(&"A `Vec<T>` or a Vec<T> here.\n\n".repeat(200)), Some(true));
    let readme = [
        "<p align=\"center\">\n  <a href=\"x\"><img src=\"y\"></a>\n  <picture><source srcset=z><img src=y></picture>\n</p>",
        "<details>\n<summary>More</summary>\n\n- one\n\n</details>",
        "<div align=center>\n<h1>Name</h1>\n<p>a <kbd>b</kbd><br><sup>c</sup></p>\n<ul>\n<li>d\n<li>e\n</ul>\n<dl><dt>f<dd>g</dl>\n</div>",
        "<table>\n<caption>c</caption>\n<thead><tr><th>a</th></tr></thead>\n<tbody><tr><td><pre><code>x</code></pre></td></tr></tbody>\n</table>",
    ];
    for text in readme {
        assert!(depth::drawable(text), "as a document: {text}");
        assert!(!refused(text, cx), "as a message: {text}");
    }
}

#[test]
fn an_opener_of_a_long_block_counts_wherever_it_stands() {
    let before = ["", "\u{feff}", " ", "   ", "\u{feff}  ", "> ", "\u{feff}> - ", "[^a]: ", "[^a\\]:b]: ", "\u{feff}[^a\\]:]: ", "words "];
    let openers = ["<pre>", "<PRE>", "<script>", "<Style>", "<textarea>", "<!-- a", "<?x", "<!X", "<![CDATA["];
    let bodies = ["\n\n<div>".repeat(40), "\n\n<span><li></li></span><span><dd></dd></span>".repeat(10)];
    for text in before.iter().flat_map(|before| openers.map(|opener| format!("{before}{opener}"))) {
        for body in &bodies {
            assert_ne!(counted(&format!("{text}{body}")), Some(true), "{text:?}");
        }
    }
    // With few tags in the whole text it is harmless, whatever else it says.
    let few = "List<?> and `<!-- a -->` of `<?xml` with a `Vec<T>` or an `Option<U>`.\n\n<br>\n";
    assert_eq!(counted(few), Some(true));
    // And generics are, at any number, one to a block.
    assert_eq!(counted(&"A `Vec<T>` or a Vec<T> here.\n\n".repeat(200)), Some(true));
}

/// Each of them beside another tag is asked about; alone it is not.
#[test]
fn an_element_read_in_a_way_of_its_own_beside_another_tag_is_asked_about() {
    let names = ["script", "style", "xmp", "iframe", "noembed", "noframes", "noscript", "plaintext", "textarea", "title", "svg", "math"];
    for name in names.into_iter().chain(["template"]) {
        assert_eq!(counted(&format!("a <br> and <{}>", name.to_uppercase())), None, "{name}");
        assert_eq!(counted(&format!("a <{name}>")), Some(true), "{name}");
    }
}

/// A byte order mark or an odd footnote label hides no container.
#[test]
fn containers_are_counted_behind_a_mark_and_a_label() {
    for before in ["", "\u{feff}", "[^a]: ", "\u{feff}[^a\\]:b]: "] {
        assert_eq!(counted(&format!("{before}{}x", "> ".repeat(200))), Some(false), "{before:?}");
    }
}

#[gpui::test]
fn a_text_the_counts_refuse_is_written_while_it_grows(cx: &mut TestAppContext) {
    holding(cx);
    let text = format!("{}{}x", generics(), "> ".repeat(200));
    assert!(Row::default().growing(&text, cx).contains(WRITTEN));
}

#[gpui::test]
fn a_text_queued_for_a_row_that_is_gone_is_not_read(cx: &mut TestAppContext) {
    holding(cx);
    // Both readers are taken.
    let mut busy = [Row::default(), Row::default()];
    for (row, words) in busy.iter_mut().zip(["x\n", "y\n"]) {
        row.shown(&format!("{words}{}", generics()), true, cx);
    }
    let text = generics();
    let mut gone = Row::default();
    gone.shown(&text, true, cx);
    assert_eq!(asked(), 2);
    drop(gone);
    cx.update(|_| {});
    answer_one(cx);
    assert_eq!(asked(), 1, "nothing is read for it");
}

#[gpui::test]
fn a_bare_return_does_not_hide_a_text_in_a_fence(cx: &mut TestAppContext) {
    holding(cx);
    assert!(refused(&format!("~~~\r~~~\r\r{}", around("<div>", "</div>", 2400)), cx));
}

#[gpui::test]
fn the_tags_of_a_line_are_not_counted(cx: &mut TestAppContext) {
    holding(cx);
    // One node with more tags than a block is read with: a comment in a line.
    assert!(!refused(&format!("a <!-- {} -->", "<b>".repeat(33)), cx));
}

/// Long answers of the usual kinds, which keep their formatting while they are written.
#[test]
fn an_ordinary_answer_is_harmless_at_every_line() {
    let list = "- **some_name** does [a thing](src/a_file.rs) with `other_name`\n".repeat(100);
    let table = format!("| a | b | c |\n|---|---|---|\n{}", "| **bold_one** | **two** | [three](src/a_file.rs) |\n".repeat(60));
    let entry = "- **scope:** what was changed ([#123](https://host/pr/123))\n";
    let changelog = format!("## 1.0\n\n{}", entry.repeat(30) + "\n## 0.9\n\n").repeat(10);
    let tight = entry.repeat(300);
    let part = "## The `Vec<T>` of *it*\n\nA paragraph with **bold**, a [link](a.rs) and `a_name[0]`, then more words to fill it.\n\n```rust\nfn f(v: Vec<u8>) { let a = [v[0]]; }\n```\n\n- one\n  - two\n    - three\n      - four\n\n";
    let report = part.repeat(60 * 1024 / part.len());
    for (name, text) in [("list", list), ("table", table), ("changelog", changelog), ("tight changelog", tight), ("report", report)] {
        let ends = text.match_indices('\n').map(|(at, _)| at + 1).step_by(7).chain([text.len()]);
        let doubtful = ends.filter(|end| counted(&text[..*end]) != Some(true)).count();
        assert_eq!(doubtful, 0, "{name}: {} marks", depth::marks(&text));
    }
}

/// What a doubtful text may hold and still be read: past it the text is written, unread.
#[test]
fn a_doubtful_text_too_slow_or_too_deep_to_read_is_refused_unread() {
    let doubtful = generics();
    assert_eq!(counted(&doubtful), None);
    let long = |words| format!("{doubtful}{}", "word\n".repeat(words));
    assert_eq!((counted(&long(12_000)), counted(&long(13_000))), (None, Some(false)), "64 KiB");
    let quoted = |deep| format!("{}x\n\n{doubtful}", "> ".repeat(deep));
    assert_eq!((counted(&quoted(15)), counted(&quoted(16))), (None, Some(false)), "containers");
    let marked = |marks| format!("[x](u) {}", "*".repeat(marks));
    assert_eq!((counted(&marked(MARKS_READ)), counted(&marked(MARKS_READ + 1))), (None, Some(false)), "marks of a block");
    // The marks of other blocks are not counted with them.
    assert_eq!(counted(&format!("{}\n\n{}", marked(5000), marked(5000))), None);
}
