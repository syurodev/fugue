//! Splits Markdown at its top-level fenced code blocks (FUG-441), so each block can scroll sideways in its own card while the
//! prose around it stays one Markdown document. As in CommonMark, a fence (opening or closing) may be indented by up to three
//! spaces; four or more is indented code. Fences inside lists and quotes start after a marker, so they stay in their prose,
//! which draws them wrapped.

/// One run of the source: prose, or one fenced block with its fence lines.
#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Prose(&'a str),
    Code(&'a str),
}

/// The line without its fence indent (up to three spaces), or `None` when it is indented further.
fn unindent(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    (line.len() - rest.len() <= 3).then_some(rest)
}

/// The fence a line opens: its character and length, when it is an opener.
fn opener(line: &str) -> Option<(char, usize)> {
    let line = unindent(line)?;
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    // The marks are ASCII, so this char count is also a byte length and indexes `line` below.
    let len = line.chars().take_while(|c| *c == mark).count();
    // A backtick fence's info string cannot hold a backtick (that is inline code).
    (len >= 3 && !(mark == '`' && line[len..].contains('`'))).then_some((mark, len))
}

/// True for a list item line: up to three spaces, then a bullet or a number with `.` or `)`, then a space or the end.
fn list_item(line: &str) -> bool {
    let Some(rest) = unindent(line) else { return false };
    let after = match rest.chars().next() {
        Some('-' | '*' | '+') => &rest[1..],
        Some(c) if c.is_ascii_digit() => {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            match rest[digits..].strip_prefix(['.', ')']) {
                Some(after) if digits <= 9 => after,
                _ => return false,
            }
        }
        _ => return false,
    };
    after.is_empty() || after.starts_with(' ')
}

fn closes(line: &str, (mark, len): (char, usize)) -> bool {
    let Some(line) = unindent(line) else { return false };
    let line = line.trim_end();
    line.len() >= len && line.chars().all(|c| c == mark)
}

/// The language of a fenced block as `split` cuts it, and its code: what the parser shows, without the fence lines.
pub fn content(block: &str) -> (Option<&str>, String) {
    let mut lines = block.split_inclusive('\n');
    let first = lines.next().unwrap_or_default();
    let Some(fence) = opener(first.trim_end_matches(['\n', '\r'])) else { return (None, String::new()) };
    let indent = first.len() - first.trim_start_matches(' ').len();
    let language = first.trim_start_matches(' ')[fence.1..].split_whitespace().next();
    let mut code = String::new();
    let mut lines = lines.peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none() && closes(line.trim_end_matches(['\n', '\r']), fence) {
            break;
        }
        // A fence's own indent is taken off each line of its code.
        let spaces = line.len() - line.trim_start_matches(' ').len();
        code.push_str(&line[spaces.min(indent)..]);
    }
    if code.ends_with('\n') {
        code.pop();
        if code.ends_with('\r') {
            code.pop();
        }
    }
    (language, code)
}

/// Whether a block as `split` cuts it has its closing fence: until then it may still grow.
pub fn closed(block: &str) -> bool {
    let mut lines = block.lines();
    let Some(fence) = lines.next().and_then(opener) else { return false };
    lines.next_back().is_some_and(|last| closes(last, fence))
}

/// Whether the code block that `block` is has its closing fence, for one in a list or a quote: `block` is the slice of
/// the text the parser read it from, with the quote marks of its later lines. One with no fence (indented code) has none.
pub fn closed_within(block: &str) -> bool {
    closing(block).is_some_and(|(closes, mut lines)| lines.next_back().is_some_and(closes))
}

/// Whether `from_block` begins with a fence that no later line of it closes: it may go on past the block.
pub fn left_open(from_block: &str) -> bool {
    closing(from_block).is_some_and(|(closes, mut lines)| !lines.any(closes))
}

/// Whether `text` ends inside a fence, in a list or a quote too: each line is read without its quote marks, indent and
/// list marker.
pub fn ends_open(text: &str) -> bool {
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        let line = line.trim_start_matches([' ', '\t', '>']);
        match open {
            Some((mark, len)) => {
                let line = line.trim_end();
                if line.len() >= len && line.chars().all(|c| c == mark) {
                    open = None;
                }
            }
            None => {
                open = opener(unmarked(line));
            }
        }
    }
    open.is_some()
}

/// `line` without the list markers it begins with.
fn unmarked(line: &str) -> &str {
    line.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '*' | '+' | '.' | ')' | ' ' | '>'))
}

/// What tells a closing line of the fence on the first line of `block`, and the lines after that one.
fn closing(block: &str) -> Option<(impl Fn(&str) -> bool, std::str::Lines<'_>)> {
    let mut lines = block.lines();
    let first = lines.next()?;
    let fence = opener(unmarked(first.trim_start_matches([' ', '\t', '>'])))?;
    let closes = move |line: &str| {
        let line = line.trim_start_matches([' ', '\t', '>']).trim_end();
        line.len() >= fence.1 && line.chars().all(|c| c == fence.0)
    };
    Some((closes, lines))
}

/// The parts of `source` in order; an unclosed fence runs to the end, as Markdown reads it.
pub fn split(source: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let (mut start, mut open_at, mut fence) = (0, None::<usize>, (' ', 0));
    let mut pos = 0;
    // An indented fence after a list item belongs to that item, not to the top level.
    let (mut in_list, mut after_blank) = (false, true);
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        match open_at {
            None => {
                let indented = text.starts_with(' ');
                if let Some(found) = opener(text).filter(|_| !(indented && in_list)) {
                    if !source[start..pos].trim().is_empty() {
                        parts.push(Part::Prose(&source[start..pos]));
                    }
                    (open_at, fence, start) = (Some(pos), found, pos);
                    in_list = false;
                } else if list_item(text) {
                    in_list = true;
                } else if !text.trim().is_empty() && !text.starts_with(' ') && after_blank {
                    in_list = false;
                }
            }
            Some(_) if closes(text, fence) => {
                parts.push(Part::Code(&source[start..pos + line.len()]));
                (open_at, start) = (None, pos + line.len());
            }
            Some(_) => {}
        }
        after_blank = text.trim().is_empty();
        pos += line.len();
    }
    let rest = &source[start..];
    if open_at.is_some() {
        parts.push(Part::Code(rest));
    } else if !rest.trim().is_empty() {
        parts.push(Part::Prose(rest));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_is_closed_once_its_closing_line_is_there() {
        assert!(closed("```mermaid\ngraph TD\n```\n"));
        assert!(closed("~~~~\na\n~~~~"));
        for open in ["```mermaid\n", "```mermaid", "```mermaid\ngraph TD\n", "```mermaid\ngraph TD\n``", "~~~~\n~~~\n"] {
            assert!(!closed(open), "{open:?}");
        }
    }

    #[test]
    fn a_fence_in_a_list_or_a_quote_is_closed_once_its_closing_line_is_there() {
        for block in ["```\n   ls\n   ```", "```\n> ls\n> ```", "~~~~\n>> ls\n>> ~~~~~", "```\n```"] {
            assert!(closed_within(block) && !left_open(&format!("{block}\nmore")), "{block:?}");
        }
        for block in ["```", "```\n   ls", "```\n> ls\n> ``", "~~~~\n  ~~~", "    ls\n    pwd", "```\n> ```x"] {
            assert!(!closed_within(block) && left_open(block) == !block.starts_with("    "), "{block:?}");
        }
    }

    #[test]
    fn a_text_cut_off_inside_a_fence_ends_open() {
        for text in ["```\nls", "1. a\n\n   ```\n   ls", "> ```\n> ls", "- ~~~\n  ls\n  ```"] {
            assert!(ends_open(text), "{text:?}");
        }
        for text in ["", "no code", "```\nls\n```", "> ```\n> ls\n> ```", "1. ```\n   ls\n   ```\n2. b", "a `x` b"] {
            assert!(!ends_open(text), "{text:?}");
        }
    }

    #[test]
    fn prose_and_fences_alternate() {
        let src = "Intro\n\n```rust\nlet a = 1;\n```\nOutro\n";
        assert_eq!(split(src), [Part::Prose("Intro\n\n"), Part::Code("```rust\nlet a = 1;\n```\n"), Part::Prose("Outro\n")]);
    }

    #[test]
    fn an_unclosed_fence_runs_to_the_end() {
        assert_eq!(split("a\n```\nx\ny"), [Part::Prose("a\n"), Part::Code("```\nx\ny")]);
    }

    #[test]
    fn a_shorter_or_other_mark_does_not_close() {
        let src = "````\n```\n~~~~\n````\n";
        assert_eq!(split(src), [Part::Code(src)]);
    }

    #[test]
    fn a_fence_may_be_indented_by_up_to_three_spaces_on_both_lines() {
        let src = "```\na\n   ```\nafter prose\n```\nb\n```\n";
        assert_eq!(split(src), [Part::Code("```\na\n   ```\n"), Part::Prose("after prose\n"), Part::Code("```\nb\n```\n")]);
        let src = "   ```\n```\n   x\n   ```\n";
        assert_eq!(split(src), [Part::Code("   ```\n```\n"), Part::Prose("   x\n"), Part::Code("   ```\n")]);
    }

    #[test]
    fn four_spaces_is_indented_code_not_a_fence() {
        let src = "    ```\n    x\n```\ny\n```\n";
        assert_eq!(split(src), [Part::Prose("    ```\n    x\n"), Part::Code("```\ny\n```\n")]);
    }

    #[test]
    fn blank_prose_between_fences_is_dropped() {
        assert_eq!(split("```\na\n```\n\n  \n```\nb\n```\n"), [Part::Code("```\na\n```\n"), Part::Code("```\nb\n```\n")]);
    }

    #[test]
    fn list_and_quote_fences_and_inline_code_stay_prose() {
        for src in ["1. step\n   ```\n   x\n   ```\n", "> ```\n> x\n", "```not `a fence`\n"] {
            assert_eq!(split(src), [Part::Prose(src)], "{src:?}");
        }
    }

    #[test]
    fn the_code_of_a_block_has_no_fence_and_no_language() {
        assert_eq!(content("```rust ignore\nlet a = 1;\n\n  b\n```\n"), (Some("rust"), "let a = 1;\n\n  b".into()));
        assert_eq!(content("  ~~~\n  a\n    b\n  ~~~"), (None, "a\n  b".into()));
        assert_eq!(content("````\n```\nx\n````\n"), (None, "```\nx".into()));
        assert_eq!(content("```sh\nstill streaming"), (Some("sh"), "still streaming".into()));
        assert_eq!(content("```"), (None, String::new()));
    }

    #[test]
    fn the_language_is_the_first_word_of_either_fences_info_string() {
        assert_eq!(content("~~~go\nx\n~~~\n").0, Some("go"));
        assert_eq!(content("``` python title=\"a.py\" {1}\nx\n```\n").0, Some("python"));
        assert_eq!(content("~~~~ sh `x`\nx\n~~~~\n").0, Some("sh"));
        for empty in ["```\nx\n```\n", "~~~   \nx\n~~~\n"] {
            assert_eq!(content(empty), (None, "x".into()), "{empty:?}");
        }
    }

    #[test]
    fn a_text_without_fences_is_one_prose_part() {
        assert_eq!(split("plain"), [Part::Prose("plain")]);
        assert!(split("").is_empty());
    }
}
