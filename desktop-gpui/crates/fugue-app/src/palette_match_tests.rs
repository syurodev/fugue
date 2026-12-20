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
    let items: Vec<String> = (0..4000).map(|i| format!("{}{i}", "a".repeat(150))).collect();
    let query = "a".repeat(60);
    let started = std::time::Instant::now();
    let (hits, total) = rank(&query, items.len(), |i| (items[i].as_str(), ""));
    assert_eq!((hits.len(), total), (MAX_ROWS, 4000));
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
}
