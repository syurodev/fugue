use super::*;
use crate::md_blocks;

fn pieces(source: &str) -> Option<Vec<Piece>> {
    let answered = read_pieces(source.into());
    loop {
        match answered.taken() {
            Some(cut) => return cut.flatten(),
            None => std::thread::yield_now(),
        }
    }
}

fn cut_of(source: &str) -> Vec<Piece> {
    pieces(source).unwrap_or_default()
}

fn defined(piece: &Piece) -> String {
    piece.definitions.iter().map(|(_, text)| text.as_ref()).collect::<Vec<_>>().join("\n")
}

/// Each piece with what it is given.
fn texts(source: &str) -> Vec<String> {
    cut_of(source).iter().map(|piece| format!("{}\n{}", piece.text, defined(piece))).collect()
}

/// Enough words to fill a piece.
fn filler() -> String {
    "Words that fill a piece of the page. ".repeat(40)
}

#[test]
fn a_piece_starts_at_every_heading_and_knows_its_lines() {
    let source = "# One\n\nText.\n\n## Two\n\nMore.\n";
    let cut = cut_of(source);
    assert_eq!(cut.iter().map(|piece| (piece.line, piece.lines)).collect::<Vec<_>>(), [(0, 3), (4, 3)]);
    assert_eq!(piece_of(&cut, 0), 0);
    assert_eq!(piece_of(&cut, 6), 1);
    // A `#` that is no heading starts nothing.
    assert_eq!(cut_of("```sh\n# a comment\n```\n\n<!--\n## old\n-->\n").len(), 1);
}

#[test]
fn a_block_of_any_size_is_never_cut_in_two() {
    let filler = filler();
    let rows = "| a | b |\n".repeat(500);
    let code = "let held = 1;\n\n# not a heading\n".repeat(500);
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
fn a_document_nested_without_end_has_no_pieces() {
    // Deeper a column at a time, after a quote mark each.
    let quoted: String = (0..300).map(|n| format!("> {}- x\n", "  ".repeat(n))).collect();
    for source in [quoted, ">".repeat(3000), format!("{}x", "- ".repeat(1000)), format!("$$\n{} x\n$$\n", ">".repeat(3000))] {
        assert_eq!(pieces(&source), None, "{}", source.get(..40).unwrap_or(&source));
    }
    // What a person writes is read: placeholders in a table, a large block of data.
    let table = format!("| a |\n|---|\n{}", "| runs <file> here |\n".repeat(60));
    let data = format!("```json\n{}```\n", "{\"a_b\": [1]},\n".repeat(3000));
    assert!(pieces(&table).is_some() && pieces(&data).is_some());
}

#[test]
fn a_piece_the_view_splits_is_given_its_definitions_for_every_part() {
    let source = "See [a][g] and a note[^n].\n\n```\ncode\n```\n\n[g]: https://a.test\n\n[^n]: With [b][h].\n\n[h]: https://b.test\n";
    let cut = cut_of(source);
    let given = defined(&cut[0]);
    assert!(["[g]:", "[^n]:", "[h]:"].iter().all(|name| given.contains(name)), "{given}");
    let parts = md_blocks::parts_given(&cut[0].text, &cut[0].definitions);
    assert!(parts[0].contains("[g]:") && parts[0].contains("[^n]:") && parts[0].contains("[h]:"), "{parts:?}");
}

#[test]
fn a_link_definition_reaches_a_part_that_wraps_its_name() {
    let source = "See [the guide][a long\nname].\n\n```\ncode\n```\n\n[a long name]: https://a.test\n";
    let cut = cut_of(source);
    let parts = md_blocks::parts_given(&cut[0].text, &cut[0].definitions);
    assert!(parts[0].contains("[a long name]: https://a.test"), "{parts:?}");
}

#[test]
fn only_the_html_too_crowded_to_draw_is_shown_as_written() {
    let tagged = format!("<div>\n{}", "<span><div></span>\n".repeat(300));
    let source = format!("# Title\n\n{tagged}\nAfter ``` it.\n");
    let cut: Vec<String> = cut_of(&source).iter().map(|piece| piece.text.to_string()).collect();
    let refused: Vec<&String> = cut.iter().filter(|piece| !crate::depth::drawable(piece)).collect();
    assert!(refused.len() == 1 && refused[0].starts_with("<div>"), "{}", refused.len());
    let written = crate::depth::written("```\n<div>");
    assert!(written.contains("shown as written") && written.ends_with("\n````\n```\n<div>\n````"), "{written}");
    assert!(crate::depth::drawable(&written));
    assert!(cut.iter().any(|piece| piece.starts_with("# Title")) && cut.iter().any(|piece| piece.starts_with("After")));
    // A table of contributors is read: what holds nothing is not counted.
    let row = "<td><a href=\"#\"><img src=\"a.png\"><br><sub><b>Name</b></sub></a><br><a href=\"#\">x</a></td>\n";
    let contributors = format!("<table>\n<tbody>\n<tr>\n{}</tr>\n</tbody>\n</table>\n", row.repeat(5));
    assert!(cut_of(&contributors).iter().all(|piece| crate::depth::drawable(&piece.text)));
}
