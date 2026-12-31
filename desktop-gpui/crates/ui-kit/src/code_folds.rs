//! The fold places of a tree, as the Kit's own highlighter finds them: its function is not exported (gpui-component
//! 1.2.0, `highlighter/input_adapter.rs`, Apache-2.0). Only a tree of a shape `plain_shape` took is walked.

use gpui_base::input::FoldRange;
use gpui_component::highlighter::SyntaxHighlighter;

/// The folds of the named nodes of more than one row of `text`, which is what `parser` read: one a start row.
pub(crate) fn folds(parser: &SyntaxHighlighter, text: &str) -> Vec<FoldRange> {
    let Some(tree) = parser.tree() else { return Vec::new() };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut found = Vec::new();
    let mut cursor = tree.walk();
    // The root is the whole file, which is not folded.
    if !cursor.goto_first_child() {
        return found;
    }
    let mut depth = 1;
    loop {
        let node = cursor.node();
        let (start, end) = (node.start_position().row, node.end_position().row);
        if node.is_named() && end > start {
            if node.end_position().column == 0 {
                if end - start >= 2 {
                    found.push(FoldRange::new(start, end));
                }
            } else {
                let first = lines.get(start).copied().unwrap_or_default();
                let last = lines.get(end).copied().unwrap_or_default();
                let rest = last.get(node.end_position().column..).unwrap_or_default();
                if !closes_opened_bracket(first, last) && !has_code_after(rest) {
                    found.push(FoldRange::new(start, end + 1));
                } else if end - start >= 2 {
                    found.push(FoldRange::new(start, end));
                }
            }
        }
        // A node on one row has no child that spans two rows.
        if end > start && cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return in_order(found);
            }
            depth -= 1;
            if depth == 0 {
                return in_order(found);
            }
        }
    }
}

fn in_order(mut folds: Vec<FoldRange>) -> Vec<FoldRange> {
    folds.sort_by_key(|fold| fold.start_line);
    folds.dedup_by_key(|fold| fold.start_line);
    folds
}

/// The first row ends with an opening bracket and the last row starts with its closer.
fn closes_opened_bracket(first_row: &str, last_row: &str) -> bool {
    let close = match first_row.trim_end().chars().last() {
        Some('(') => ')',
        Some('[') => ']',
        Some('{') => '}',
        _ => return false,
    };
    last_row.trim_start().starts_with(close)
}

/// Text after a node on its last row is code, not just separators or a trailing comment.
fn has_code_after(rest: &str) -> bool {
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';' || c == ',');
    !(rest.is_empty() || rest.starts_with("--") || rest.starts_with("//") || rest.starts_with('#'))
}
