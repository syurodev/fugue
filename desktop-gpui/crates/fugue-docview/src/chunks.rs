//! A long document cut into pieces that are read on their own (FUG-496), so that only the pieces in view are laid out.
//! A cut is made only where Markdown starts a new block anyway: before a heading, after a blank line before a line that
//! continues nothing, or before a top-level list item of a very long list. Never inside a fenced block.

use gpui::SharedString;

use crate::fences::{opens, shuts};

/// A piece is cut at the next place after it has this many bytes. Small enough to be parsed as it is drawn.
const PIECE: usize = 1024;
/// A list with no blank line is cut between its items once the piece is this long.
const LIST_PIECE: usize = 3072;
/// A block that no cut of the above reaches is cut by lines past these sizes: prose and tables, and, only for a block
/// no one writes by hand, a fenced one (its copy button then copies the piece).
const BLOCK: usize = 32 * 1024;
const FENCE: usize = 256 * 1024;
/// The most bytes of `[label]: address` lines every piece is given, so that its links of that form still resolve.
const DEFINITIONS: usize = 2048;

/// One piece of a document and the line it starts on, 0-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub text: SharedString,
    pub line: u32,
}

fn starts_block(line: &str) -> bool {
    let first = line.chars().next();
    // An indented line, an item or a quote may carry on the block before the blank line.
    first.is_some_and(|c| !c.is_whitespace() && !matches!(c, '-' | '*' | '+' | '>' | '|') && !c.is_ascii_digit())
}

fn heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    rest.len() < line.len() && line.len() - rest.len() <= 6 && rest.starts_with(' ')
}

fn item(line: &str) -> bool {
    ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
}

fn definition(line: &str) -> bool {
    line.starts_with('[') && line.find("]:").is_some_and(|at| at > 1)
}

/// A piece that is still too long, cut between its lines. A fenced block is closed and opened again, and a table is
/// given its head again.
fn hard(text: &str, line: u32, out: &mut Vec<(String, u32)>) {
    let first = text.lines().next().unwrap_or_default();
    let fence = opens(first);
    let limit = if fence.is_some() { FENCE } else { BLOCK };
    if text.len() <= limit {
        return out.push((text.to_owned(), line));
    }
    let table = text.lines().nth(1).filter(|rule| first.starts_with('|') && rule.starts_with('|') && rule.contains("---"));
    let head = match (fence, table) {
        (Some(_), _) => format!("{first}\n"),
        (None, Some(rule)) => format!("{first}\n{rule}\n"),
        (None, None) => String::new(),
    };
    let tail = fence.map(|(mark, length)| format!("{}\n", mark.to_string().repeat(length))).unwrap_or_default();
    let (mut piece, mut start, mut number) = (String::new(), line, line);
    for whole in text.split_inclusive('\n') {
        // A line longer than a piece is cut where it must be.
        let mut rest = whole;
        while !rest.is_empty() {
            let mut at = rest.len().min(limit);
            while !rest.is_char_boundary(at) {
                at -= 1;
            }
            let (part, after) = rest.split_at(at.max(1).min(rest.len()));
            if !piece.is_empty() && piece.len() + part.len() > limit {
                if !piece.ends_with('\n') {
                    piece.push('\n');
                }
                piece.push_str(&tail);
                out.push((std::mem::replace(&mut piece, head.clone()), start));
                start = number;
            }
            piece.push_str(part);
            rest = after;
        }
        number += 1;
    }
    out.push((piece, start));
}

pub fn chunks(source: &str) -> Vec<Chunk> {
    let mut definitions = String::new();
    let mut fence = None;
    for line in source.lines() {
        match fence {
            Some(open) if shuts(line, open) => fence = None,
            Some(_) => {}
            None => {
                fence = opens(line);
                if definition(line) && definitions.len() + line.len() < DEFINITIONS {
                    definitions.push_str(line);
                    definitions.push('\n');
                }
            }
        }
    }
    let mut out: Vec<Chunk> = Vec::new();
    let (mut start, mut start_line, mut at) = (0, 0_u32, 0);
    let mut fence = None;
    let mut blank = false;
    // Front matter is one block however it looks inside.
    let mut front = source.starts_with("---\n") || source.starts_with("---\r\n");
    let mut push = |from: usize, to: usize, line: u32| {
        let text = source.get(from..to).unwrap_or_default();
        if text.trim().is_empty() {
            return;
        }
        let mut pieces = Vec::new();
        hard(text, line, &mut pieces);
        for (mut text, line) in pieces {
            // Definitions draw nothing, so a piece that uses none is left as it is.
            if !definitions.is_empty() && text.contains('[') {
                text = format!("{text}\n\n{definitions}");
            }
            out.push(Chunk { text: text.into(), line });
        }
    };
    for (number, line) in source.split_inclusive('\n').enumerate() {
        let bare = line.trim_end_matches(['\n', '\r']);
        let long = at - start;
        match fence {
            Some(open) => {
                if shuts(bare, open) {
                    fence = None;
                }
            }
            None if front => front = number == 0 || !matches!(bare, "---" | "..."),
            None => {
                let cut = long >= PIECE && (heading(bare) || (blank && starts_block(bare))) || long >= LIST_PIECE && item(bare);
                if cut {
                    push(start, at, start_line);
                    (start, start_line) = (at, u32::try_from(number).unwrap_or(u32::MAX));
                }
                fence = opens(bare);
            }
        }
        blank = bare.trim().is_empty();
        at += line.len();
    }
    push(start, source.len(), start_line);
    out
}

/// The piece that holds `line`, 0-based.
pub fn chunk_of(chunks: &[Chunk], line: u32) -> usize {
    chunks.partition_point(|chunk| chunk.line <= line).saturating_sub(1)
}

#[cfg(test)]
#[path = "chunks_tests.rs"]
mod tests;
