//! The colours of a fenced code block, in the place of the Kit's own highlighter of a `TextView`: that one parses on
//! the UI thread with no bound, and some texts crash the grammar or hold the thread for seconds. Found in FUG-705.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::time::Duration;

use gpui::{App, HighlightStyle};
use gpui_base::text::{CodeBlock, TextViewDefaults};
use gpui_component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};
use gpui_component::{ActiveTheme as _, Rope};

use crate::code_bounds::parsable;

/// A parse that takes longer is given up and the block stays plain.
const PARSE_BUDGET: Duration = Duration::from_millis(100);
/// Colouring costs the square of the children of one node, and of the depth: a tree past either stays plain. A file
/// of usual code is far under both.
const MAX_CHILDREN: usize = 4096;
const MAX_DEPTH: u32 = 500;
/// A block past this that only grew keeps the colours it has, and its new end stays plain: parsing it whole at every
/// piece of a streamed answer would take most of each frame.
const REPARSE_BYTES: usize = 16 * 1024;
/// How many blocks are remembered.
const KEPT: usize = 32;

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

/// Puts this highlighter in the place of the Kit's. The Kit writes its own back at every change of its theme, so this
/// goes after the last one. A view keeps the colours of a block while it is handed the same highlighter.
pub(crate) fn install_code_colors(cx: &mut App) {
    let theme = cx.theme().highlight_theme.clone();
    PAINTER.with(|painter| painter.borrow_mut().seen.clear());
    TextViewDefaults::global(cx)
        .with_code_block_highlighter(move |block: &CodeBlock| {
            let grammar = block.lang().and_then(|tag| LanguageRegistry::singleton().language(&tag));
            grammar.map_or_else(Vec::new, |grammar| colours(&grammar.name, &block.code(), &theme))
        })
        .install(cx);
}

/// A text that was coloured, or given up (`None`).
struct Seen {
    grammar: String,
    text: String,
    styles: Option<Highlights>,
}

#[derive(Default)]
struct Painter {
    // Compiling a grammar's queries costs more than a parse of a usual block.
    parsers: HashMap<String, SyntaxHighlighter>,
    seen: VecDeque<Seen>,
}

thread_local! {
    static PAINTER: RefCell<Painter> = RefCell::default();
}

/// The styles of `code` read as `grammar`; none when it may not be parsed, is too slow to parse or of a shape too slow
/// to colour. A block that was plain stays plain as it grows.
fn colours(grammar: &str, code: &str, theme: &HighlightTheme) -> Highlights {
    if !parsable(grammar, code) {
        return Vec::new();
    }
    PAINTER.with(|painter| painter.borrow_mut().paint(grammar, code, theme))
}

impl Painter {
    fn paint(&mut self, grammar: &str, code: &str, theme: &HighlightTheme) -> Highlights {
        let older = |seen: &Seen| seen.grammar == grammar && !seen.text.is_empty() && code.starts_with(&seen.text);
        if let Some(at) = self.seen.iter().position(older) {
            let seen = &self.seen[at];
            let grew = seen.text.len() < code.len();
            match &seen.styles {
                None => return Vec::new(),
                Some(styles) if !grew || code.len() > REPARSE_BYTES => return styles.clone(),
                // The same block, longer: the older one is not needed again.
                Some(_) => drop(self.seen.remove(at)),
            }
        }
        let styles = self.parse(grammar, code, theme);
        self.seen.truncate(KEPT - 1);
        self.seen.push_front(Seen { grammar: grammar.to_owned(), text: code.to_owned(), styles: styles.clone() });
        styles.unwrap_or_default()
    }

    fn parse(&mut self, grammar: &str, code: &str, theme: &HighlightTheme) -> Option<Highlights> {
        let parser = self.parsers.entry(grammar.to_owned()).or_insert_with(|| SyntaxHighlighter::new(grammar));
        if !parser.update(None, &Rope::from_str(code), Some(PARSE_BUDGET)) {
            // What is left of a parse given up belongs to another text.
            self.parsers.remove(grammar);
            return None;
        }
        plain_shape(parser).then(|| parser.styles(&(0..code.len()), theme))
    }
}

/// True if no node of the tree is too wide or too deep to colour.
fn plain_shape(parser: &SyntaxHighlighter) -> bool {
    let Some(tree) = parser.tree() else { return true };
    let mut cursor = tree.walk();
    let mut depth = 0;
    loop {
        if cursor.node().child_count() as usize > MAX_CHILDREN || depth > MAX_DEPTH {
            return false;
        }
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
            depth -= 1;
        }
    }
}

#[cfg(test)]
#[path = "code_colors_tests.rs"]
mod tests;
