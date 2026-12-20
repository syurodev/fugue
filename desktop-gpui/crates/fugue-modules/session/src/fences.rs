//! Splits Markdown at its top-level fenced code blocks (FUG-441), so each block can scroll sideways in its own card while the
//! prose around it stays one Markdown document. A fence counts only when it starts at the first column; fences inside lists
//! and quotes stay in their prose, which draws them wrapped.

/// One run of the source: prose, or one fenced block with its fence lines.
#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Prose(&'a str),
    Code(&'a str),
}

/// The fence a line opens: its character and length, when it is a top-level opener.
fn opener(line: &str) -> Option<(char, usize)> {
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = line.chars().take_while(|c| *c == mark).count();
    // A backtick fence's info string cannot hold a backtick (that is inline code).
    (len >= 3 && !(mark == '`' && line[len..].contains('`'))).then_some((mark, len))
}

fn closes(line: &str, (mark, len): (char, usize)) -> bool {
    let line = line.trim_end();
    line.len() >= len && line.chars().all(|c| c == mark)
}

/// The parts of `source` in order; an unclosed fence runs to the end, as Markdown reads it.
pub fn split(source: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let (mut start, mut open_at, mut fence) = (0, None::<usize>, (' ', 0));
    let mut pos = 0;
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        match open_at {
            None => {
                if let Some(found) = opener(text) {
                    if pos > start {
                        parts.push(Part::Prose(&source[start..pos]));
                    }
                    (open_at, fence, start) = (Some(pos), found, pos);
                }
            }
            Some(_) if closes(text, fence) => {
                parts.push(Part::Code(&source[start..pos + line.len()]));
                (open_at, start) = (None, pos + line.len());
            }
            Some(_) => {}
        }
        pos += line.len();
    }
    if start < source.len() {
        let rest = &source[start..];
        parts.push(if open_at.is_some() { Part::Code(rest) } else { Part::Prose(rest) });
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn indented_fences_and_inline_code_stay_prose() {
        for src in ["1. step\n   ```\n   x\n   ```\n", "> ```\n> x\n", "```not `a fence`\n"] {
            assert_eq!(split(src), [Part::Prose(src)], "{src:?}");
        }
    }

    #[test]
    fn a_text_without_fences_is_one_prose_part() {
        assert_eq!(split("plain"), [Part::Prose("plain")]);
        assert!(split("").is_empty());
    }
}
