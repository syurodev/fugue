//! The diff of an Edit, Write or MultiEdit call, built from the tool input. The event does not
//! carry the file, so the diff lists the changed lines under the path headers without hunk
//! positions, which would be invented.

use crate::wire::{self, Obj, Read};

pub(crate) struct Change {
    pub(crate) change: &'static str,
    pub(crate) path: String,
    pub(crate) diff: String,
    pub(crate) added: i64,
    pub(crate) removed: i64,
}

struct Input {
    path: String,
    content: String,
    pairs: Vec<(String, String)>,
}

fn read(input: &str) -> Read<Input> {
    let body = Obj::parse(input)?;
    let single = (body.str("old_string")?, body.str("new_string")?);
    let edits = body.get("edits").map(|raw| wire::objects(raw)).transpose()?.unwrap_or_default();
    let mut pairs = edits.into_iter().map(|e| Ok((e.str("old_string")?, e.str("new_string")?))).collect::<Read<Vec<_>>>()?;
    if pairs.is_empty() {
        pairs.push(single);
    }
    Ok(Input { path: body.str("file_path")?, content: body.str("content")?, pairs })
}

/// Appends each line with its mark; a trailing newline adds no empty line.
fn lines(diff: &mut String, mark: char, text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut count = 0;
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        diff.push(mark);
        diff.push_str(line);
        diff.push('\n');
        count += 1;
    }
    count
}

/// `None` for an unreadable input or one without a path.
pub(crate) fn file_change(tool: &str, input: &str) -> Option<Change> {
    let input = read(input).ok().filter(|input| !input.path.is_empty())?;
    let path = input.path;
    let mut diff = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    let (mut added, mut removed) = (0, 0);
    let change = if tool == "Write" {
        added = lines(&mut diff, '+', &input.content);
        "add"
    } else {
        for (old, new) in &input.pairs {
            removed += lines(&mut diff, '-', old);
            added += lines(&mut diff, '+', new);
        }
        "modify"
    };
    Some(Change { change, path, diff, added, removed })
}
