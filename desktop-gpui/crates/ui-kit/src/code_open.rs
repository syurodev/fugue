//! A bare fence that is still being written is not coloured: what it is read as would change with its code, line by
//! line (FUG-716). A component view cannot be handed a painter of its own, so the view of a message that may still grow
//! notes its text here, and the app's painter asks whether a block is one of its open ones.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::SharedString;
use gpui_base::text::CodeBlock;

/// Whether `from_block` begins with a fence that no later line of it closes.
pub type FenceOpen = fn(from_block: &str) -> bool;

/// More texts than are ever written at once; past it all are dropped, and a view that still writes notes its own again.
const KEPT: usize = 64;

thread_local! {
    static WRITING: RefCell<HashMap<SharedString, (SharedString, FenceOpen)>> = RefCell::default();
}

/// Notes that the view `key` shows `written`, which may still grow; `None` once it is whole.
pub fn note_writing(key: SharedString, written: Option<(SharedString, FenceOpen)>) {
    WRITING.with(|writing| {
        let mut writing = writing.borrow_mut();
        let Some(written) = written else {
            writing.remove(&key);
            return;
        };
        if writing.len() >= KEPT {
            writing.clear();
        }
        writing.insert(key, written);
    });
}

/// Whether `block` names no language and is an open fence of a text being written. The view may still show an older
/// parse than the noted text, which only grows: the block is looked for by where it starts. A note may outlive its view,
/// so all of the block's lines have to be there.
pub(crate) fn still_open(block: &CodeBlock) -> bool {
    let Some(span) = block.span.filter(|_| block.lang().is_none()) else { return false };
    let code = block.code();
    WRITING.with(|writing| {
        writing.borrow().values().any(|(written, open)| {
            let same = written.get(span.start..span.end).is_some_and(|slice| holds(slice, &code));
            same && written.get(span.start..).is_some_and(open)
        })
    })
}

/// Whether the lines of `slice` after its first are those of `code`, each behind its indent and quote marks.
fn holds(slice: &str, code: &str) -> bool {
    let blank = |line: &str| line.trim_start_matches([' ', '\t', '>']).is_empty();
    let mut body: Vec<&str> = slice.lines().skip(1).map(str::trim_end).collect();
    let code: Vec<&str> = code.trim_end().lines().map(str::trim_end).collect();
    // Only what the code does not have: a last line of a lone `>` is code that reads as a quote mark.
    while body.len() > code.len() && body.last().is_some_and(|line| blank(line)) {
        body.pop();
    }
    body.len() == code.len() && body.iter().zip(code).all(|(line, code)| if code.is_empty() { blank(line) } else { line.ends_with(code) })
}
