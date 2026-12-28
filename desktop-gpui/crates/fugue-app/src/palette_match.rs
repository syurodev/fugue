//! The palette's matching and ranking (FUG-431): pure, no GPUI, so every rule is a plain test.
//!
//! Rule. Query and text are folded to lower-case base letters (accents removed, d with stroke as d, so NFC and NFD
//! spellings agree) and the query's spaces are dropped; a text matches when the query is a subsequence of it. Among the ways to lay the query over the text the best one scores: each matched character is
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

#[cfg(test)]
thread_local! {
    /// The cells the alignments of this thread filled: the work, which a test counts.
    static CELLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One alignment of the query over a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Match {
    pub(crate) score: i32,
    /// Char indices of the matched characters, ascending.
    pub(crate) positions: Vec<usize>,
}

/// Letters that match their unaccented base (Latin and Vietnamese), lower case; `\u{111}` (d with stroke) matches `d`.
const BASES: [(char, &str); 19] = [
    ('a', "\u{e0}\u{e1}\u{e2}\u{e3}\u{e4}\u{e5}\u{101}\u{103}\u{105}\u{1ce}\u{1ea1}\u{1ea3}\u{1ea5}\u{1ea7}\u{1ea9}\u{1eab}\u{1ead}\u{1eaf}\u{1eb1}\u{1eb3}\u{1eb5}\u{1eb7}"),
    ('c', "\u{e7}\u{107}\u{109}\u{10b}\u{10d}"),
    ('d', "\u{10f}\u{111}"),
    ('e', "\u{e8}\u{e9}\u{ea}\u{eb}\u{113}\u{115}\u{117}\u{119}\u{11b}\u{1eb9}\u{1ebb}\u{1ebd}\u{1ebf}\u{1ec1}\u{1ec3}\u{1ec5}\u{1ec7}"),
    ('g', "\u{11d}\u{11f}\u{121}\u{123}"),
    ('h', "\u{125}\u{127}"),
    ('i', "\u{ec}\u{ed}\u{ee}\u{ef}\u{129}\u{12b}\u{12d}\u{12f}\u{131}\u{1d0}\u{1ecb}\u{1ec9}"),
    ('j', "\u{135}"),
    ('k', "\u{137}"),
    ('l', "\u{13a}\u{13c}\u{13e}\u{140}\u{142}"),
    ('n', "\u{f1}\u{144}\u{146}\u{148}\u{149}"),
    ('o', "\u{f2}\u{f3}\u{f4}\u{f5}\u{f6}\u{f8}\u{14d}\u{14f}\u{151}\u{1a1}\u{1d2}\u{1ecd}\u{1ecf}\u{1ed1}\u{1ed3}\u{1ed5}\u{1ed7}\u{1ed9}\u{1edb}\u{1edd}\u{1edf}\u{1ee1}\u{1ee3}"),
    ('r', "\u{155}\u{157}\u{159}"),
    ('s', "\u{15b}\u{15d}\u{15f}\u{161}"),
    ('t', "\u{163}\u{165}\u{167}"),
    ('u', "\u{f9}\u{fa}\u{fb}\u{fc}\u{169}\u{16b}\u{16d}\u{16f}\u{171}\u{173}\u{1b0}\u{1d4}\u{1ee5}\u{1ee7}\u{1ee9}\u{1eeb}\u{1eed}\u{1eef}\u{1ef1}"),
    ('w', "\u{175}"),
    ('y', "\u{fd}\u{ff}\u{177}\u{1ef3}\u{1ef5}\u{1ef7}\u{1ef9}"),
    ('z', "\u{17a}\u{17c}\u{17e}"),
];

fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// The letter `c` matches as: lower case, accents removed, `None` for a combining mark (it belongs to the letter
/// before it, so NFC and NFD spellings of a word fold to the same letters).
fn fold(c: char) -> Option<char> {
    if is_mark(c) {
        return None;
    }
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase());
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    Some(BASES.iter().find(|(_, group)| group.contains(lower)).map_or(lower, |(base, _)| *base))
}

fn query_chars(query: &str) -> Vec<char> {
    query.chars().filter(|c| !c.is_whitespace()).take(MAX_QUERY).filter_map(fold).collect()
}

/// A word starts at the text's start, after anything that is not a letter or digit, and at a lower-to-upper step.
/// `base` holds one char per folded letter, so a combining mark never splits a word.
fn starts_word(base: &[char], at: usize) -> bool {
    match at.checked_sub(1).map(|prev| base[prev]) {
        None => true,
        Some(prev) => !prev.is_alphanumeric() || (prev.is_lowercase() && base[at].is_uppercase()),
    }
}

/// The best alignment of `query` over `text`, or `None` when it is not a subsequence. An empty query matches with
/// score 0 and no positions. Accents are ignored (`viet` finds `Vi\u{1ec7}t`, `d` finds `\u{111}`) and so is the
/// normalization form; positions are char indices into `text` as given, and a matched letter's combining marks are
/// included so the whole letter is highlighted.
pub(crate) fn fuzzy(query: &str, text: &str) -> Option<Match> {
    let q = query_chars(query);
    if q.is_empty() {
        return Some(Match { score: 0, positions: Vec::new() });
    }
    let raw: Vec<char> = text.chars().take(MAX_TEXT).collect();
    let (mut base, mut folded, mut origin) = (Vec::new(), Vec::new(), Vec::new());
    for (index, c) in raw.iter().enumerate() {
        if let Some(letter) = fold(*c) {
            base.push(*c);
            folded.push(letter);
            origin.push(index);
        }
    }
    let mut next = 0;
    for c in &folded {
        if next < q.len() && *c == q[next] {
            next += 1;
        }
    }
    if next < q.len() {
        return None;
    }
    let found = align(&q, &base, &folded)?;
    let mut positions = Vec::new();
    for at in found.positions {
        let start = origin[at];
        positions.push(start);
        positions.extend((start + 1..raw.len()).take_while(|k| is_mark(raw[*k])));
    }
    Some(Match { score: found.score, positions })
}

fn align(q: &[char], base: &[char], folded: &[char]) -> Option<Match> {
    let (n, m) = (folded.len(), q.len());
    #[cfg(test)]
    CELLS.set(CELLS.get() + n * m);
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
            let here = MATCH + if starts_word(base, j) { BOUNDARY } else { 0 };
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
    rank_keeping(query, count, texts, |_| false)
}

/// [`rank`] where the items `kept` says stay when the matcher knows nothing of them: last, nothing highlighted.
pub(crate) fn rank_keeping<'a>(
    query: &str,
    count: usize,
    texts: impl Fn(usize) -> (&'a str, &'a str),
    kept: impl Fn(usize) -> bool,
) -> (Vec<Hit>, usize) {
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
            (None, None) => kept(index).then(|| Hit { index, score: i32::MIN, field: Field::Primary, positions: Vec::new() }),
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
