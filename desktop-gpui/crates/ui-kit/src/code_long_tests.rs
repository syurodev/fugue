use gpui_component::highlighter::HighlightTheme;

use super::*;
use crate::code_cut::cut;

fn blob(length: usize) -> String {
    "d09GMgABAAAAA/IoABAAAAAC+Nw8AAPHC//AAB".repeat(length / 38 + 1)
}

#[test]
fn only_a_line_long_because_of_base64_is_taken() {
    let font = format!("src: url(data:x;base64,{});", blob(30_000));
    let code = "var a = 1; ".repeat(2_000);
    let text = format!("a {{\n{font}\n{code}\nshort\n}}\n");
    assert_eq!(long_lines(&text, &cut(&text)), std::iter::once(4..4 + font.len()).collect::<Vec<_>>());
}

#[test]
fn no_more_than_so_many_lines_are_taken() {
    let text = format!("url({})\n", blob(10_100)).repeat(MAX_LINES + 8);
    assert_eq!(long_lines(&text, &cut(&text)).len(), MAX_LINES);
}

#[test]
fn no_more_than_so_many_marks_are_made_and_none_past_what_is_read() {
    let line = format!("{}{}", "a;".repeat(4_000), blob(20_000));
    let text = format!("{line}\n{line}");
    let cut = cut(&text);
    let lines = long_lines(&text, &cut);
    assert_eq!(lines.len(), 2);
    let spans = Spans::of_every_other_byte(cut.text.len(), "keyword");
    let theme = HighlightTheme::default_dark();
    assert_eq!(marks(&lines, &spans, &cut, text.len(), &*theme).len(), MAX_MARKS);
    assert!(marks(&lines, &spans, &cut, line.len() - 1, &*theme).is_empty());
}
