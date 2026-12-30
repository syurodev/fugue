//! Whether a message is nested deeper than the view can draw (FUG-496). The view converts and lays out what is nested
//! by calling itself, so a text nested without end kills the client.
//!
//! Two steps. `plainly_shallow` is a count so blunt that it can be seen to be at or above the depth; almost every
//! message passes it and is drawn at once. What does not pass is read by the parser (`safe`), off the UI thread.

use gpui::SharedString;

use crate::depth;

/// The most the count may be. Each unit is at most one node, and `depth` allows as many nodes.
const PLAIN: usize = 30;

/// What may open a container, or indent one, at the start of a line. A BOM and every blank count, more than the
/// parser takes.
fn mark_or_blank(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_digit() || matches!(c, '\u{feff}' | '>' | '-' | '+' | '*' | '.' | ')')
}

/// Whether `text` cannot be deeper than `PLAIN`, whatever it says:
/// - a quote or a list takes at least one character a level at the start of its line, so the longest such run;
/// - emphasis and strikethrough take two delimiters a level and do not cross an empty line, so half the most
///   `* _ ~` between two empty lines;
/// - HTML takes a `<` and a letter a level, counted over the whole text.
///
/// Footnote definitions nest behind their label, so a text with one is never plain.
pub(crate) fn plainly_shallow(text: &str) -> bool {
    if text.contains("[^") {
        return false;
    }
    let (mut run, mut marks, mut most) = (0, 0, 0);
    // A CR and an LF end one line, not two: an empty line between them would start the count again.
    for line in text.split('\n').flat_map(|line| line.strip_suffix('\r').unwrap_or(line).split('\r')) {
        if line.bytes().all(|b| matches!(b, b' ' | b'\t')) {
            marks = 0;
        }
        let start = line.chars().take_while(|c| mark_or_blank(*c)).map(|c| if c == '\t' { 4 } else { 1 });
        run = run.max(start.sum::<usize>());
        marks += line.bytes().filter(|b| matches!(b, b'*' | b'_' | b'~')).count();
        most = most.max(marks);
    }
    let tags = text.split('<').skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic())).count();
    run + most / 2 + tags <= PLAIN
}

/// The parser takes time by the square of the containers opened on one line: seconds for a few thousand. A line
/// with more than this is deeper than the view draws anyway, so the text is not read.
const CONTAINERS: usize = 100;

/// Whether some line of `text` opens more containers than the parser is given. A `>`, a list mark before a blank and a
/// footnote label count; a rule written without blanks does not.
fn too_many_containers(text: &str) -> bool {
    text.split(['\n', '\r']).any(|line| {
        let (mut rest, mut found) = (line, 0);
        loop {
            let after = rest.trim_start_matches(mark_or_blank);
            let prefix = rest.get(..rest.len() - after.len()).unwrap_or_default();
            let mut chars = prefix.chars().peekable();
            while let Some(c) = chars.next() {
                let listed = matches!(c, '-' | '+' | '*' | '.' | ')') && chars.peek().is_none_or(|next| next.is_whitespace());
                found += usize::from(c == '>' || listed);
            }
            match after.strip_prefix("[^").and_then(|label| label.split_once("]:")) {
                Some((_, held)) => (rest, found) = (held, found + 1),
                None => return found > CONTAINERS,
            }
        }
    })
}

/// What the view may be handed for `text`: itself, or itself with each top-level block of too crowded HTML as written;
/// `None` when it is too deep to draw at all. Reads with the parser: never on the UI thread.
pub(crate) fn safe(text: &SharedString) -> Option<SharedString> {
    if plainly_shallow(text) {
        return Some(text.clone());
    }
    if too_many_containers(text) {
        return None;
    }
    if depth::drawable(text) {
        return Some(text.clone());
    }
    let root = depth::tree(text)?;
    let mut out = text.to_string();
    // From the end, so that the places of the blocks before stay.
    for block in root.children().into_iter().flatten().rev() {
        let Some(at) = block.position() else { continue };
        let from = text.get(..at.start.offset).and_then(|before| before.rfind('\n')).map_or(0, |n| n + 1);
        let Some(source) = text.get(from..at.end.offset).filter(|source| depth::crowded_text(source)) else { continue };
        out.replace_range(from..at.end.offset, &format!("\n{}\n", depth::written(source)));
    }
    depth::dismantle(root);
    // Read again as a whole: what was put in must not have changed how the rest reads.
    depth::drawable(&out).then(|| out.into())
}

#[cfg(test)]
#[path = "nesting_tests.rs"]
mod tests;
