//! The palette's match and rank rule (FUG-431) as plain tests.

use super::*;

fn titles<'a>(items: &'a [&'a str], query: &str) -> Vec<&'a str> {
    rank(query, items.len(), |i| (items[i], "")).0.iter().map(|h| items[h.index]).collect()
}

#[test]
fn a_query_matches_only_as_a_case_insensitive_subsequence() {
    assert!(fuzzy("nws", "New session").is_some());
    assert!(fuzzy("NEW", "new session").is_some());
    assert!(fuzzy("wne", "New session").is_none(), "order matters");
    assert!(fuzzy("xyz", "New session").is_none());
    assert!(fuzzy("zz", "z").is_none(), "each query character needs its own text character");
}

#[test]
fn spaces_in_the_query_are_ignored_and_an_empty_query_matches_everything() {
    assert_eq!(fuzzy("new sess", "New session").map(|m| m.positions), Some(vec![0, 1, 2, 4, 5, 6, 7]));
    assert_eq!(fuzzy("", "anything"), Some(Match { score: 0, positions: vec![] }));
    assert_eq!(fuzzy("   ", "anything"), Some(Match { score: 0, positions: vec![] }));
}

#[test]
fn positions_are_char_indices_and_prefer_word_starts() {
    assert_eq!(fuzzy("ss", "Split Slot").map(|m| m.positions), Some(vec![0, 6]));
    assert_eq!(fuzzy("é", "Café").map(|m| m.positions), Some(vec![3]), "chars, not bytes");
}

#[test]
fn a_run_of_characters_beats_scattered_ones() {
    let run = fuzzy("lay", "Layout").map(|m| m.score);
    let scattered = fuzzy("lay", "Load all yes").map(|m| m.score);
    assert!(run > scattered, "{run:?} vs {scattered:?}");
}

#[test]
fn rank_orders_by_score_then_shorter_title_then_source_order() {
    let items = ["Open Settings", "Toggle theme", "Open Inbox", "Open Accounts", "Open Vault"];
    assert_eq!(titles(&items, "open i"), ["Open Inbox", "Open Settings"]);
    let tied = ["Beta one", "Beta two", "Beta"];
    assert_eq!(titles(&tied, "beta"), ["Beta", "Beta one", "Beta two"], "shorter first, then source order");
    assert_eq!(titles(&items, ""), items, "no query keeps the source order");
}

#[test]
fn a_word_start_match_ranks_above_a_mid_word_one() {
    let items = ["Reopen", "Open"];
    assert_eq!(titles(&items, "op"), ["Open", "Reopen"]);
}

#[test]
fn a_hit_on_the_secondary_text_ranks_below_the_same_hit_on_the_title() {
    let items = [("Fix bug", "alpha"), ("alpha notes", "zeta")];
    let (hits, total) = rank("alpha", 2, |i| items[i]);
    assert_eq!(total, 2);
    assert_eq!((hits[0].index, hits[0].field), (1, Field::Primary));
    assert_eq!((hits[1].index, hits[1].field), (0, Field::Secondary));
    assert_eq!(hits[1].positions, vec![0, 1, 2, 3, 4], "the positions are in the secondary text");
}

#[test]
fn a_better_secondary_hit_beats_a_poor_title_hit() {
    let items = [("axlxpxhxa", "alpha")];
    let (hits, _) = rank("alpha", 1, |i| items[i]);
    assert_eq!(hits[0].field, Field::Secondary);
}

#[test]
fn rank_caps_the_rows_but_reports_how_many_matched() {
    let items: Vec<String> = (0..MAX_ROWS + 25).map(|i| format!("session {i}")).collect();
    let (hits, total) = rank("sess", items.len(), |i| (items[i].as_str(), ""));
    assert_eq!((hits.len(), total), (MAX_ROWS, MAX_ROWS + 25));
    let (none, zero) = rank("qqq", items.len(), |i| (items[i].as_str(), ""));
    assert_eq!((none.len(), zero), (0, 0));
}

#[test]
fn thousands_of_items_with_a_long_repetitive_query_stay_bounded() {
    let items: Vec<String> = (0..4000).map(|i| format!("{}{i}", "a".repeat(1_000))).collect();
    let query = "a".repeat(600);
    CELLS.set(0);
    let (hits, total) = rank(&query, items.len(), |i| (items[i].as_str(), ""));
    assert_eq!((hits.len(), total), (MAX_ROWS, 4000));
    // Of each text and of the query only the first part takes part, however long they are.
    assert_eq!(CELLS.get(), items.len() * MAX_TEXT * MAX_QUERY);
}

/// "Việt Nam" precomposed (NFC) and as base letters plus combining marks (NFD).
const VIET_NFC: &str = "Vi\u{1ec7}t Nam";
const VIET_NFD: &str = "Vie\u{323}\u{302}t Nam";

#[test]
fn accents_are_ignored_in_the_query_and_in_the_text() {
    assert!(fuzzy("viet", VIET_NFC).is_some());
    assert!(fuzzy("vi\u{1ec7}t", "Viet Nam").is_some(), "an accented query finds the plain text");
    assert!(fuzzy("d", "\u{110}\u{1ea1}i h\u{1ecd}c").is_some(), "d finds the d with stroke");
    assert!(fuzzy("\u{111}", "Dai hoc").is_some());
    assert!(fuzzy("nguyen", "Nguy\u{1ec5}n V\u{103}n").is_some());
    assert!(fuzzy("x", VIET_NFC).is_none());
}

#[test]
fn nfc_and_nfd_text_match_the_same_and_score_the_same() {
    for query in ["viet", "vnam", "vi\u{1ec7}t"] {
        let (nfc, nfd) = (fuzzy(query, VIET_NFC), fuzzy(query, VIET_NFD));
        assert!(nfc.is_some() && nfd.is_some(), "{query}");
        assert_eq!(nfc.map(|m| m.score), nfd.map(|m| m.score), "{query}");
    }
}

#[test]
fn a_matched_letter_highlights_its_combining_marks_too() {
    // V i e + dot below + circumflex t: the e is char 2, its two marks are 3 and 4.
    assert_eq!(fuzzy("viet", VIET_NFD).map(|m| m.positions), Some(vec![0, 1, 2, 3, 4, 5]));
    assert_eq!(fuzzy("viet", VIET_NFC).map(|m| m.positions), Some(vec![0, 1, 2, 3]));
}

#[test]
fn a_combining_mark_does_not_split_a_word() {
    // "n" after "e + marks" is mid-word, not a word start; "N" of Nam after the space is.
    let mid = fuzzy("n", "Vie\u{323}\u{302}n").map(|m| m.score);
    let start = fuzzy("n", "Vie n").map(|m| m.score);
    assert!(start > mid, "{start:?} vs {mid:?}");
}

#[test]
fn rank_finds_vietnamese_titles_by_their_plain_spelling() {
    let items = ["Ghi ch\u{fa} cu\u{1ed9}c h\u{1ecd}p", "Review PR", VIET_NFD];
    assert_eq!(titles(&items, "viet"), [VIET_NFD]);
    assert_eq!(titles(&items, "cuoc hop"), [items[0]]);
}
