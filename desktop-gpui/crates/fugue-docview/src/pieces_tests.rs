use super::*;

fn texts(source: &str) -> Vec<String> {
    pieces(source).iter().map(|piece| piece.text.to_string()).collect()
}

/// Enough words to fill a piece.
fn filler() -> String {
    "Words that fill a piece of the page. ".repeat(40)
}

#[test]
fn a_piece_starts_at_every_heading_and_knows_its_lines() {
    let source = "# One\n\nText.\n\n## Two\n\nMore.\n";
    let cut = pieces(source);
    assert_eq!(cut.iter().map(|piece| (piece.line, piece.lines)).collect::<Vec<_>>(), [(0, 3), (4, 3)]);
    assert_eq!(piece_of(&cut, 0), 0);
    assert_eq!(piece_of(&cut, 6), 1);
    // A `#` that is no heading starts nothing.
    assert_eq!(pieces("```sh\n# a comment\n```\n\n<!--\n## old\n-->\n").len(), 1);
}

#[test]
fn a_block_of_any_size_is_never_cut_in_two() {
    let filler = filler();
    let rows = "| a | b |\n".repeat(5000);
    let code = "let held = 1;\n\n# not a heading\n".repeat(3000);
    let blocks = [
        format!("| h | i |\n|---|---|\n{rows}"),
        format!("```rust\n{code}```"),
        format!("<!--\n{filler}\n## Old section\n-->"),
        format!("<pre>\n{filler}\n# kept\n</pre>"),
        format!("$$\n{filler}\n# a sum\n$$"),
        format!("- {filler}\n\n- {filler}\n\n- last"),
    ];
    for block in &blocks {
        let source = format!("## Data\n\n{block}\n");
        let cut = texts(&source);
        assert!(cut.iter().any(|piece| piece.contains(block.trim_end())), "cut: {}", block.get(..40).unwrap_or(block));
    }
}

#[test]
fn a_piece_is_given_what_it_refers_to_and_nothing_else() {
    let filler = filler();
    let source = format!(
        "See [the guide][g] and a note[^n].\n\n```\ncode\n```\n\n{filler}\n\n## Other\n\n[Note]: this is a paragraph.\n\n[g]: https://a.test\n[unused]: https://b.test\n\n[^n]: The note,\n    on two lines.\n"
    );
    let cut = texts(&source);
    assert!(cut[0].contains("[g]: https://a.test") && cut[0].contains("The note,\n    on two lines."), "{}", cut[0]);
    assert!(!cut[0].contains("unused"));
    let other = cut.iter().find(|piece| piece.starts_with("## Other")).map(String::as_str).unwrap_or_default();
    assert_eq!(other.matches("this is a paragraph").count(), 1);
    assert_eq!(cut.iter().filter(|piece| piece.contains("this is a paragraph")).count(), 1);
}

#[test]
fn a_document_nested_without_end_is_one_piece_shown_as_written() {
    let source = format!("# T\n\n{}x\n", ">".repeat(2000));
    let cut = pieces(&source);
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].text.as_ref(), source);
    assert!(crate::nesting::tame(&cut[0].text).starts_with("```text\n# T"));
}

#[test]
fn the_head_of_a_long_document_is_the_first_pieces_of_it() {
    let section = |n: usize| format!("## Part {n}\n\n{}\n\n", filler());
    let source: String = (0..40).map(section).collect();
    let (first, all) = (head(&source).unwrap_or_default(), pieces(&source));
    assert!(first.len() > 2 && first.len() < all.len());
    assert_eq!(first, all[..first.len()]);
    // A block the head is cut inside is left to the whole.
    let fence = format!("# T\n\nText.\n\n## Code\n\n```\n{}```\n", "# not a heading\n\n".repeat(3000));
    assert!(head(&fence).unwrap_or_default().iter().all(|piece| !piece.text.contains("not a heading")));
    assert_eq!(head("# short\n"), None);
}
