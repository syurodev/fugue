use super::*;

fn joined(chunks: &[Chunk]) -> String {
    chunks.iter().map(|chunk| chunk.text.as_ref()).collect()
}

#[test]
fn a_long_document_is_cut_into_small_pieces_that_lose_nothing() {
    let source: String =
        (0..400).map(|n| format!("## Part {n}\n\nWords of part {n}, enough of them to fill a line.\n\n- one\n- two\n\n")).collect();
    let pieces = chunks(&source);
    assert!(pieces.len() > 20, "{}", pieces.len());
    assert_eq!(joined(&pieces), source);
    assert!(pieces.iter().all(|piece| piece.text.len() < 2 * PIECE));
    // Each starts where it says it does.
    for piece in &pieces {
        assert_eq!(source.lines().nth(piece.line as usize), piece.text.lines().next());
    }
    let line = pieces[3].line;
    assert_eq!((chunk_of(&pieces, line), chunk_of(&pieces, line - 1), chunk_of(&pieces, 0)), (3, 2, 0));
}

#[test]
fn a_fenced_block_and_front_matter_are_not_cut() {
    let code = format!("```sh\n{}```\n", "# not a heading\n\ntext\n".repeat(300));
    let pieces = chunks(&code);
    assert_eq!(pieces.len(), 1);
    let front = format!("---\n{}---\n", "key: value\n\nmore: x\n".repeat(200));
    assert_eq!(chunks(&front).len(), 1);
}

#[test]
fn a_very_long_list_is_cut_between_its_items_and_definitions_reach_every_piece() {
    let list = "- an item with a few words in it\n".repeat(1000);
    assert!(chunks(&list).len() > 5);
    let source = format!("[site]: https://example.com\n\n{}", "# See [site]\n\ntext text text text text text text\n\n".repeat(100));
    assert!(chunks(&source).iter().all(|piece| piece.text.contains("[site]: https://example.com")));
}

#[test]
fn a_block_too_long_to_draw_at_once_is_cut_by_lines() {
    let table = format!("| a | b |\n| --- | --- |\n{}", "| one | two |\n".repeat(6000));
    let pieces = chunks(&table);
    assert!(pieces.len() > 1);
    assert!(pieces.iter().all(|piece| piece.text.starts_with("| a | b |\n| --- |") && piece.text.len() <= BLOCK + 64));
    let fence = format!("```sh\n{}```\n", "echo a line\n".repeat(30_000));
    let pieces = chunks(&fence);
    assert!(pieces.len() > 1);
    assert!(pieces.iter().all(|piece| piece.text.starts_with("```sh\n") && piece.text.trim_end().ends_with("```")));
    let line = "word ".repeat(100_000);
    assert!(chunks(&line).iter().all(|piece| piece.text.len() <= BLOCK + 1));
}
