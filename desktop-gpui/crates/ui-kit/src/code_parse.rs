//! The child's part (FUG-714): reads a file and colours it. It runs in a process of its own, which is killed when a
//! text takes too long or too much (`fugue-native`, `colour`), so what cannot be stopped from inside is bounded there.

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use gpui_component::highlighter::{LanguageRegistry, SyntaxHighlighter};
use gpui_component::Rope;
use tree_sitter::{ParseOptions, ParseState, Parser};

use crate::code_bounds::{allowed, Plain, MAX_FILE_BYTES};
use crate::code_colors::{shaped, MAX_CHILDREN};
use crate::code_folds::folds;
use crate::code_html::{colour_parts, parts};
use crate::code_spans::{coloured, coloured_by_the_kit};
use crate::code_wire::{answer, read_request, Parsed};
use crate::grammars::{parser_name, RUST_WITH_MACROS};

/// Answers one request of the app (`code_wire`).
pub fn answer_colour_request(request: &[u8]) -> Vec<u8> {
    let read = read_request(request).map_or(Err(Plain::Failed), |(grammar, budget, text)| parse(grammar, text, budget));
    answer(&read)
}

/// `text` as `grammar` reads it, within `budget`: parsing and colouring ask the time as they go and stop, where the C
/// code lets them. A parser is new for each file, so nothing of one is in the next; the queries, which cost more to
/// compile than a usual parse, are kept (`code_spans`).
pub(crate) fn parse(grammar: &str, text: &str, budget: Duration) -> Result<Parsed, Plain> {
    let name = parser_name(grammar, text.len());
    allowed(grammar, text, MAX_FILE_BYTES)?;
    let deadline = Instant::now() + budget;
    // A grammar that hands parts to another is coloured by the Kit, which cannot be stopped: its shape is bounded as a
    // block's is, which costs little. Any other is stopped by the time, so only its depth is bounded.
    if name == RUST_WITH_MACROS || name == "markdown" {
        let mut parser = SyntaxHighlighter::new(name);
        if !parser.update(None, &Rope::from_str(text), Some(budget)) {
            return Err(Plain::TooSlow);
        }
        let Some(tree) = parser.tree() else { return Ok(Parsed::default()) };
        if !shaped(tree, MAX_CHILDREN) {
            return Err(Plain::Shape);
        }
        return Ok(Parsed { spans: coloured_by_the_kit(&parser, text.len()), folds: folds(tree, text) });
    }
    // A name of no grammar gives no colours, as in a block.
    let Some(language) = LanguageRegistry::singleton().language(name).and_then(|config| config.language) else {
        return Ok(Parsed::default());
    };
    let mut parser = Parser::new();
    parser.set_language(&language).map_err(|_| Plain::Failed)?;
    let mut progress = |_: &ParseState| {
        if Instant::now() >= deadline {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut progress);
    let mut read = |at: usize, _| text.as_bytes().get(at..).unwrap_or_default();
    let tree = parser.parse_with_options(&mut read, None, Some(options)).ok_or(Plain::TooSlow)?;
    if !shaped(&tree, usize::MAX) {
        return Err(Plain::Shape);
    }
    let mut spans = coloured(name, &tree, text, deadline)?;
    // Under the page's own deadline, and in this process: what cannot be stopped ends with it.
    if name == "html" {
        colour_parts(&mut spans, &parts(&tree, text), text, usize::MAX, deadline);
    }
    Ok(Parsed { spans, folds: folds(&tree, text) })
}

#[cfg(test)]
#[path = "code_parse_tests.rs"]
mod tests;
