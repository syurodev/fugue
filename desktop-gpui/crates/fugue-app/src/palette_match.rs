//! The palette's matching and ranking (FUG-431): pure, no GPUI, so every rule is a plain test.
//!
//! Rule. The query is lower-cased and its spaces are dropped; a text matches when the query is a subsequence of it
//! (case-insensitive). Among the ways to lay the query over the text the best one scores: each matched character is
//! worth `MATCH`; a character that starts a word (the text's start, after a non-letter or digit, or a lower-to-upper
//! step) gains `BOUNDARY`; a character right after the previous match gains `CONSECUTIVE`; every skipped character
//! between two matches costs `GAP`, and each of the first ten characters skipped before the first match costs `LEAD`.
//! A hit on an item's secondary text (a workspace name, a keyword) counts `SECONDARY_PENALTY` less than the same hit on
//! its title and highlights nothing in the title. Hits sort by score, then by the shorter title, then by position in
//! the source list (stable). An empty query keeps every item in source order. Only the first `MAX_TEXT` characters of
//! a text and `MAX_QUERY` of the query take part, which bounds the work per item.

/// How many rows the palette draws; the rest wait for a narrower query.
pub(crate) const MAX_ROWS: usize = 50;

const MAX_TEXT: usize = 160;
const MAX_QUERY: usize = 48;
const MATCH: i32 = 16;
const BOUNDARY: i32 = 10;
const CONSECUTIVE: i32 = 12;
const GAP: i32 = 3;
const LEAD: i32 = 1;
const SECONDARY_PENALTY: i32 = 40;
/// Below this a cell holds no alignment (scores never get near it).
const NONE: i32 = i32::MIN / 4;

/// One alignment of the query over a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub(crate) score: i32,
    /// Char indices of the matched characters, ascending.
    pub(crate) positions: Vec<usize>,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn query_chars(query: &str) -> Vec<char> {
    query.chars().filter(|c| !c.is_whitespace()).take(MAX_QUERY).map(fold).collect()
}

fn starts_word(text: &[char], at: usize) -> bool {
    match at.checked_sub(1).map(|prev| text[prev]) {
        None => true,
        Some(prev) => !prev.is_alphanumeric() || (prev.is_lowercase() && text[at].is_uppercase()),
    }
}

/// The best alignment of `query` over `text`, or `None` when it is not a subsequence. An empty query matches with
/// score 0 and no positions.
pub(crate) fn fuzzy(query: &str, text: &str) -> Option<Match> {
    let q = query_chars(query);
    if q.is_empty() {
        return Some(Match { score: 0, positions: Vec::new() });
    }
    let raw: Vec<char> = text.chars().take(MAX_TEXT).collect();
    let folded: Vec<char> = raw.iter().copied().map(fold).collect();
    let mut next = 0;
    for c in &folded {
        if next < q.len() && *c == q[next] {
            next += 1;
        }
    }
    if next < q.len() {
        return None;
    }
    align(&q, &raw, &folded)
}

fn align(q: &[char], raw: &[char], folded: &[char]) -> Option<Match> {
    let (n, m) = (folded.len(), q.len());
    let mut score = vec![NONE; n * m];
    let mut from = vec![usize::MAX; n * m];
    for i in 0..m {
        // Best `score[i-1][k] - GAP * (j-k-1)` over k <= j-2, with the k that gives it.
        let mut gap = (NONE, usize::MAX);
        for j in 0..n {
            if i > 0 && j >= 2 {
                let skipped = score[(i - 1) * n + j - 2];
                gap = if gap.0 > NONE { (gap.0 - GAP, gap.1) } else { gap };
                if skipped > NONE && skipped - GAP > gap.0 {
                    gap = (skipped - GAP, j - 2);
                }
            }
            if folded[j] != q[i] {
                continue;
            }
            let here = MATCH + if starts_word(raw, j) { BOUNDARY } else { 0 };
            if i == 0 {
                score[j] = here - LEAD * j.min(10) as i32;
                continue;
            }
            let mut best = (NONE, usize::MAX);
            if j >= 1 && score[(i - 1) * n + j - 1] > NONE {
                best = (score[(i - 1) * n + j - 1] + CONSECUTIVE, j - 1);
            }
            if gap.0 > best.0 {
                best = gap;
            }
            if best.0 > NONE {
                score[i * n + j] = best.0 + here;
                from[i * n + j] = best.1;
            }
        }
    }
    let last = (0..n).filter(|j| score[(m - 1) * n + j] > NONE).max_by_key(|j| (score[(m - 1) * n + j], std::cmp::Reverse(*j)))?;
    let total = score[(m - 1) * n + last];
    let mut positions = vec![last];
    let mut at = last;
    for i in (1..m).rev() {
        at = from[i * n + at];
        positions.push(at);
    }
    positions.reverse();
    Some(Match { score: total, positions })
}

/// Which text of an item matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Primary,
    Secondary,
}

/// An item that matched, by its place in the source list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) index: usize,
    pub(crate) score: i32,
    pub(crate) field: Field,
    /// Char positions in the text of `field`.
    pub(crate) positions: Vec<usize>,
}

/// The ranked hits of `query` over `count` items, each given by `texts(i)` as (title, secondary), at most `MAX_ROWS`
/// of them, and how many matched in all.
pub(crate) fn rank<'a>(query: &str, count: usize, texts: impl Fn(usize) -> (&'a str, &'a str)) -> (Vec<Hit>, usize) {
    let mut hits: Vec<(Hit, usize)> = Vec::new();
    for index in 0..count {
        let (title, secondary) = texts(index);
        let primary = fuzzy(query, title);
        let second = if secondary.is_empty() { None } else { fuzzy(query, secondary) };
        let hit = match (primary, second) {
            (Some(p), Some(s)) if s.score - SECONDARY_PENALTY > p.score => {
                Some(Hit { index, score: s.score - SECONDARY_PENALTY, field: Field::Secondary, positions: s.positions })
            }
            (Some(p), _) => Some(Hit { index, score: p.score, field: Field::Primary, positions: p.positions }),
            (None, Some(s)) => Some(Hit { index, score: s.score - SECONDARY_PENALTY, field: Field::Secondary, positions: s.positions }),
            (None, None) => None,
        };
        if let Some(hit) = hit {
            hits.push((hit, title.chars().count()));
        }
    }
    let total = hits.len();
    if !query_chars(query).is_empty() {
        // Stable: equal score and title length keep the source order.
        hits.sort_by(|(a, a_len), (b, b_len)| b.score.cmp(&a.score).then(a_len.cmp(b_len)));
    }
    hits.truncate(MAX_ROWS);
    (hits.into_iter().map(|(hit, _)| hit).collect(), total)
}

#[cfg(test)]
#[path = "palette_match_tests.rs"]
mod tests;
