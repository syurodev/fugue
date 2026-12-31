//! The colours of a fenced code block, in the place of the Kit's own highlighter of a `TextView`: that one parses on
//! the UI thread with no bound, and some texts hold the thread for seconds. It also knows fewer tags. Found in FUG-705.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{App, HighlightStyle, SharedString};
use gpui_base::text::{CodeBlock, TextViewDefaults};
use gpui_component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_component::{ActiveTheme as _, Rope};
use tree_sitter::Tree;

use crate::code_bounds::{allowed, block_limit};
use crate::code_cut::cut;
use crate::code_html::block_styles;
use crate::code_language::language_of;
use crate::code_open::still_open;
use crate::draw_end::DrawEnd;
use crate::grammars::{parser_name, register_grammars};
use crate::languages::grammar_of_tag;

/// A parse that takes longer is given up and the block stays plain.
const PARSE_BUDGET: Duration = Duration::from_millis(100);
/// Colouring costs the square of the children of one node, and of the depth: a tree past either stays plain. A file
/// of usual code is far under both.
pub(crate) const MAX_CHILDREN: usize = 4096;
const MAX_DEPTH: u32 = 500;
/// The deadline of a painter that measures no time.
const NO_END: Duration = Duration::from_secs(3600);
/// A block past this that only grew keeps the colours it has, and its new end stays plain: parsing it whole at every
/// piece of a streamed answer would take most of each frame.
const REPARSE_BYTES: usize = 16 * 1024;
/// What the blocks of one draw may take together. Past it a block over `SMALL_BYTES` stays plain, and past twice
/// this every block does, so a message of many slow blocks costs no more than one.
const DRAW_BUDGET: Duration = Duration::from_millis(150);
const SMALL_BYTES: usize = 4 * 1024;
/// How many blocks are remembered.
const KEPT: usize = 32;
/// How often the text of a card that does not parse in time is tried.
const CARD_PARSES: u8 = 3;

type Highlights = Vec<(Range<usize>, HighlightStyle)>;

/// Makes `painter` what colours the blocks of every view that is handed none of its own. It is not asked about a bare
/// fence that is still being written.
pub fn set_code_painter(painter: impl Fn(&CodeBlock) -> Highlights + Send + Sync + 'static, cx: &mut App) {
    TextViewDefaults::global(cx)
        .with_code_block_highlighter(move |block: &CodeBlock| match still_open(block) {
            true => Vec::new(),
            false => painter(block),
        })
        .install(cx);
}

/// Puts this highlighter in the place of the Kit's. The Kit writes its own back at every change of its theme, so this
/// goes after the last one. A view keeps the colours of a block while it is handed the same highlighter.
pub(crate) fn install_code_colors(cx: &mut App) {
    register_grammars();
    let theme = cx.theme().highlight_theme.clone();
    PAINTER.with(|painter| painter.borrow_mut().seen.clear());
    let draw = DrawEnd::watch(cx, || PAINTER.with(|painter| painter.borrow_mut().spent = Duration::ZERO));
    let painter = move |block: &CodeBlock| {
        let styles = block_colours(block.lang(), &block.code(), &theme);
        draw.ask();
        styles
    };
    set_code_painter(painter, cx);
}

/// The colours of a block whose fence names `tag`; one that names none is read as what its code plainly is (FUG-716).
fn block_colours(tag: Option<SharedString>, code: &str, theme: &HighlightTheme) -> Highlights {
    let grammar = language_of(tag, code).and_then(|tag| grammar_of_tag(&tag));
    grammar.map_or_else(Vec::new, |grammar| colours(grammar, code, theme))
}

/// A text that was coloured, or given up (`None`).
struct Seen {
    grammar: String,
    text: String,
    styles: Option<Highlights>,
    /// The parses of this text that ran out of time.
    late: u8,
}

/// The painter of the app; a test makes its own with `default`, which reads no clock.
#[derive(Default)]
struct Painter {
    /// What a parse may take. Without one no time is measured, so no draw uses up its share either.
    parse_budget: Option<Duration>,
    // Compiling a grammar's queries costs more than a parse of a usual block.
    parsers: HashMap<String, SyntaxHighlighter>,
    seen: VecDeque<Seen>,
    /// The time parsing and colouring took in the current draw.
    spent: Duration,
}

thread_local! {
    static PAINTER: RefCell<Painter> = RefCell::new(Painter { parse_budget: Some(PARSE_BUDGET), ..Painter::default() });
}

/// The styles of `code` read as `grammar`; none when it may not be parsed, is too slow to parse or of a shape too slow
/// to colour. A block that was plain stays plain as it grows.
pub(crate) fn colours(grammar: &str, code: &str, theme: &HighlightTheme) -> Highlights {
    let cut = cut(code);
    if allowed(grammar, &cut.text, block_limit(grammar)).is_err() {
        return Vec::new();
    }
    let styles = PAINTER.with(|painter| painter.borrow_mut().paint(grammar, &cut.text, theme));
    cut.spread(styles, 0..code.len())
}

/// The colours of a text a caller draws itself. It is whole, so only the very same one is taken from the memory, not
/// a shorter one it starts with. `None` while it is not coloured: to be asked again at a later draw.
pub(crate) fn card_colours(grammar: &str, code: &str, theme: &HighlightTheme) -> Option<Highlights> {
    let cut = cut(code);
    if allowed(grammar, &cut.text, block_limit(grammar)).is_err() {
        return Some(Vec::new());
    }
    let styles = PAINTER.with(|painter| painter.borrow_mut().card(grammar, &cut.text, theme))?;
    Some(cut.spread(styles, 0..code.len()))
}

/// Leaves the current draw no time to parse in, for a test of a caller.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn spend_draw_budget() {
    PAINTER.with(|painter| painter.borrow_mut().spent = 3 * DRAW_BUDGET);
}

impl Painter {
    fn card(&mut self, grammar: &str, code: &str, theme: &HighlightTheme) -> Option<Highlights> {
        let mut late = 0;
        if let Some(seen) = self.seen.iter().find(|seen| seen.grammar == grammar && seen.text == code) {
            match &seen.styles {
                Some(styles) => return Some(styles.clone()),
                // Given up for its shape, or slow every time: plain for good.
                None if seen.late == 0 || seen.late >= CARD_PARSES => return Some(Vec::new()),
                None => late = seen.late,
            }
        }
        if self.had_its_share(code) {
            return None;
        }
        let (styles, timed_out) = self.parse(grammar, code, theme);
        late += u8::from(timed_out);
        let again = timed_out && late < CARD_PARSES;
        self.remember(grammar, code, styles.clone(), late);
        (!again).then(|| styles.unwrap_or_default())
    }

    /// True once the draw has spent what `code` may still be parsed in.
    fn had_its_share(&self, code: &str) -> bool {
        self.spent > 2 * DRAW_BUDGET || (self.spent > DRAW_BUDGET && code.len() > SMALL_BYTES)
    }

    fn remember(&mut self, grammar: &str, code: &str, styles: Option<Highlights>, late: u8) {
        self.seen.retain(|seen| seen.grammar != grammar || seen.text != code);
        self.seen.truncate(KEPT - 1);
        self.seen.push_front(Seen { grammar: grammar.to_owned(), text: code.to_owned(), styles, late });
    }

    fn paint(&mut self, grammar: &str, code: &str, theme: &HighlightTheme) -> Highlights {
        let older = |seen: &&Seen| seen.grammar == grammar && !seen.text.is_empty() && code.starts_with(&seen.text);
        let longest = self.seen.iter().filter(older).max_by_key(|seen| seen.text.len());
        let mut grown_from = None;
        if let Some(seen) = longest {
            match &seen.styles {
                None => return Vec::new(),
                Some(styles) if seen.text.len() == code.len() => return styles.clone(),
                // Old colours for a text under twice as long: a longer one only happens to start the same.
                Some(styles) if code.len() > REPARSE_BYTES && code.len() < 2 * seen.text.len() => return styles.clone(),
                Some(styles) => grown_from = Some((seen.text.len(), styles.clone())),
            }
        }
        if self.had_its_share(code) {
            // The draw has had its share. A block that had colours keeps them.
            return grown_from.map_or_else(Vec::new, |(_, styles)| styles);
        }
        // The same block, longer: the older one is not needed again.
        if let Some((length, _)) = grown_from {
            self.seen.retain(|seen| seen.grammar != grammar || seen.text.len() != length || !code.starts_with(&seen.text));
        }
        let (styles, timed_out) = self.parse(grammar, code, theme);
        self.remember(grammar, code, styles.clone(), u8::from(timed_out));
        styles.unwrap_or_default()
    }

    /// The styles, and whether the parse ran out of time.
    fn parse(&mut self, grammar: &str, code: &str, theme: &HighlightTheme) -> (Option<Highlights>, bool) {
        let name = parser_name(grammar, code.len());
        // Compiling is once for a grammar, so it is not the block's to pay.
        let parser = self.parsers.entry(name.to_owned()).or_insert_with(|| SyntaxHighlighter::new(name));
        let start = Instant::now();
        let parsed = parser.update(None, &Rope::from_str(code), self.parse_budget);
        let deadline = start + self.parse_budget.unwrap_or(NO_END);
        let styles = (parsed && plain_shape(parser, MAX_CHILDREN)).then(|| {
            let page = parser.tree().and_then(|tree| block_styles(name, tree, code, theme, MAX_CHILDREN, deadline));
            page.unwrap_or_else(|| parser.styles(&(0..code.len()), theme))
        });
        if self.parse_budget.is_some() {
            self.spent += start.elapsed();
        }
        if !parsed {
            // What is left of a parse given up belongs to another text.
            self.parsers.remove(name);
        }
        (styles, !parsed)
    }
}

/// True if no node of the tree has more than `widest` children and none is too deep.
fn plain_shape(parser: &SyntaxHighlighter, widest: usize) -> bool {
    parser.tree().is_none_or(|tree| shaped(tree, widest))
}

/// The same of a tree.
pub(crate) fn shaped(tree: &Tree, widest: usize) -> bool {
    let mut cursor = tree.walk();
    let mut depth = 0;
    loop {
        if cursor.node().child_count() as usize > widest || depth > MAX_DEPTH {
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
