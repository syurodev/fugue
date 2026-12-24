//! `Root` already draws the window's border, and a second one stops the pointer's moves before the text selection
//! sees them, so no crate draws its own (FUG-610).

use std::path::Path;

/// The name alone, not the end of a longer one.
fn calls_it(line: &str, needle: &str) -> bool {
    line.match_indices(needle).any(|(at, _)| !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
}

fn calls(dir: &Path, needle: &str, found: &mut Vec<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display()));
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            calls(&path, needle, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            if source.lines().any(|line| !line.trim_start().starts_with("//") && calls_it(line, needle)) {
                found.push(path.display().to_string());
            }
        }
    }
}

#[test]
fn no_crate_draws_a_second_window_border() {
    // Built from two halves, so this file does not find itself.
    let needle = concat!("window_", "border(");
    let mut found = Vec::new();
    calls(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), needle, &mut found);
    assert!(found.is_empty(), "Root draws the window border; a second one breaks drag selection: {found:?}");
}
