//! GitHub-style alerts and display math in assistant text (FUG-559), cut out of the prose before it is parsed. The Kit
//! Markdown view draws neither, so each becomes a block of its own, as `fences.rs` does for fenced code.
//!
//! - `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]` (any case) alone on the first line of a top-level
//!   quote, then the quote's lines: an alert. Its title is the marker's own word, so the wording is the text's and not ours.
//! - `$$` alone on a line up to the next `$$` line, or `$$ ... $$` on one line: display math. There is no math renderer
//!   (PM decision), so it is shown as its source in a code block.
//!
//! Lines that only continue a quote lazily (no `>`) end the alert, which the CommonMark reading would extend; that is a
//! known difference, listed in the README.

use ui_kit::NO_GUESS;

/// The five alert kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl Kind {
    fn of(word: &str) -> Option<Self> {
        match word.to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note),
            "TIP" => Some(Self::Tip),
            "IMPORTANT" => Some(Self::Important),
            "WARNING" => Some(Self::Warning),
            "CAUTION" => Some(Self::Caution),
            _ => None,
        }
    }
}

/// One run of prose text.
#[derive(Debug, PartialEq, Eq)]
pub enum Block {
    Prose(String),
    /// An alert: its kind, the marker's word with a capital first letter ("Note"), and its Markdown body.
    Alert {
        kind: Kind,
        title: String,
        body: String,
    },
    /// The source of display math, as a fenced block ready for the code view.
    Math(String),
}

fn unindent(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    (line.len() - rest.len() <= 3).then_some(rest)
}

/// The marker of an alert line: `> [!KIND]`, with nothing after it.
fn marker(line: &str) -> Option<(Kind, String)> {
    let rest = unindent(line)?.strip_prefix('>')?.trim();
    let word = rest.strip_prefix("[!")?.strip_suffix(']')?;
    let kind = Kind::of(word)?;
    let mut title = word.to_ascii_lowercase();
    title[..1].make_ascii_uppercase();
    Some((kind, title))
}

/// The text of a quote line without its `>` and the one space after it; `None` when it is not a quote line.
fn quoted(line: &str) -> Option<&str> {
    let rest = unindent(line)?.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// A math fence made of the source between two `$$`: tagged as the app's own (so it is given no language), and a fence
/// longer than any run of backticks in the source, so the source cannot close it.
fn math(source: &str) -> Block {
    let (mut longest, mut run) = (0, 0);
    for c in source.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    Block::Math(format!("{fence}{NO_GUESS}\n{}\n{fence}\n", source.trim_matches('\n')))
}

/// `$$ x $$` on one line: its source.
fn one_line_math(line: &str) -> Option<&str> {
    let inner = unindent(line)?.trim_end().strip_prefix("$$")?.strip_suffix("$$")?;
    (!inner.trim().is_empty()).then(|| inner.trim())
}

fn push_prose(blocks: &mut Vec<Block>, text: &mut String) {
    if !text.trim().is_empty() {
        blocks.push(Block::Prose(std::mem::take(text)));
    }
    text.clear();
}

/// The blocks of `prose` in order. Text with neither an alert nor display math is one `Prose` block.
pub fn split(prose: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut text = String::new();
    let mut lines = prose.split_inclusive('\n').peekable();
    // The marker counts only on the first line of a quote, as in GitHub.
    let mut in_quote = false;
    while let Some(line) = lines.next() {
        let bare = line.trim_end_matches(['\n', '\r']);
        let first_of_quote = !std::mem::replace(&mut in_quote, quoted(bare).is_some());
        if let Some((kind, title)) = marker(bare).filter(|_| first_of_quote) {
            push_prose(&mut blocks, &mut text);
            let mut body = String::new();
            while let Some(next) = lines.next_if(|l| quoted(l.trim_end_matches(['\n', '\r'])).is_some()) {
                body.push_str(quoted(next.trim_end_matches(['\n', '\r'])).unwrap_or_default());
                body.push('\n');
            }
            blocks.push(Block::Alert { kind, title, body });
            in_quote = false;
        } else if let Some(source) = one_line_math(bare) {
            push_prose(&mut blocks, &mut text);
            blocks.push(math(source));
        } else if unindent(bare).is_some_and(|l| l.trim_end() == "$$") {
            // An unclosed `$$` is plain text, so only a closed pair is cut out.
            let mut rest = lines.clone();
            let mut source = String::new();
            let closed = rest.by_ref().any(|l| {
                let done = unindent(l.trim_end_matches(['\n', '\r'])).is_some_and(|t| t.trim_end() == "$$");
                if !done {
                    source.push_str(l);
                }
                done
            });
            if closed {
                push_prose(&mut blocks, &mut text);
                blocks.push(math(&source));
                lines = rest;
            } else {
                text.push_str(line);
            }
        } else {
            text.push_str(line);
        }
    }
    push_prose(&mut blocks, &mut text);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(kind: Kind, title: &str, body: &str) -> Block {
        Block::Alert { kind, title: title.into(), body: body.into() }
    }

    #[test]
    fn plain_text_is_one_block() {
        assert_eq!(split("hello\n\n> a quote\n"), vec![Block::Prose("hello\n\n> a quote\n".into())]);
        assert_eq!(split(""), vec![]);
    }

    #[test]
    fn an_alert_is_cut_out_with_its_marker_word_as_the_title() {
        let blocks = split("before\n\n> [!warning]\n> be careful\n> **really**\n\nafter\n");
        assert_eq!(
            blocks,
            vec![
                Block::Prose("before\n\n".into()),
                alert(Kind::Warning, "Warning", "be careful\n**really**\n"),
                Block::Prose("\nafter\n".into()),
            ]
        );
    }

    #[test]
    fn every_kind_is_known_and_an_unknown_marker_stays_a_quote() {
        for (word, kind) in [("NOTE", Kind::Note), ("Tip", Kind::Tip), ("IMPORTANT", Kind::Important), ("CAUTION", Kind::Caution)] {
            let blocks = split(&format!("> [!{word}]\n> x\n"));
            assert!(matches!(&blocks[..], [Block::Alert { kind: k, .. }] if *k == kind), "{word}");
        }
        assert_eq!(split("> [!DANGER]\n> x\n"), vec![Block::Prose("> [!DANGER]\n> x\n".into())]);
        assert_eq!(split("> [!NOTE] text after\n> x\n"), vec![Block::Prose("> [!NOTE] text after\n> x\n".into())]);
    }

    #[test]
    fn an_alert_ends_at_the_first_line_that_is_not_quoted() {
        let blocks = split("> [!TIP]\n> one\n\n> two\n");
        assert_eq!(blocks, vec![alert(Kind::Tip, "Tip", "one\n"), Block::Prose("\n> two\n".into())]);
    }

    #[test]
    fn an_empty_alert_is_still_an_alert() {
        assert_eq!(split("> [!NOTE]\n"), vec![alert(Kind::Note, "Note", "")]);
    }

    #[test]
    fn display_math_shows_as_its_source_in_a_code_block() {
        assert_eq!(split("$$\nx^2 + y^2\n$$\n"), vec![Block::Math("```as-written\nx^2 + y^2\n```\n".into())]);
        assert_eq!(
            split("a\n$$ e = mc^2 $$\nb\n"),
            vec![Block::Prose("a\n".into()), Block::Math("```as-written\ne = mc^2\n```\n".into()), Block::Prose("b\n".into()),]
        );
    }

    #[test]
    fn a_math_fence_is_longer_than_any_backtick_run_in_its_source() {
        assert_eq!(split("$$\na ```` b\n$$\n"), vec![Block::Math("`````as-written\na ```` b\n`````\n".into())]);
    }

    #[test]
    fn a_marker_in_the_middle_of_a_quote_is_not_an_alert() {
        let text = "> intro\n> [!NOTE]\n> x\n";
        assert_eq!(split(text), vec![Block::Prose(text.into())]);
    }

    #[test]
    fn an_unclosed_dollar_pair_and_inline_math_stay_text() {
        assert_eq!(split("$$\nnever closed\n"), vec![Block::Prose("$$\nnever closed\n".into())]);
        assert_eq!(split("costs $5 and $x$\n"), vec![Block::Prose("costs $5 and $x$\n".into())]);
    }
}
