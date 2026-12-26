//! How a query becomes FTS5 match expressions, how an entry outside the index is matched, and the
//! snippet of a match.

use std::collections::HashSet;

use crate::sql::EntryRow;
use crate::text;

const SNIPPET_CHARS: usize = 160;
const MAX_GRAMS: usize = 24;

/// The runs of letters and digits.
pub(super) fn word_tokens(query: &str) -> Vec<&str> {
    text::fields_by(query, |c| !text::is_letter(c) && !text::is_digit(c)).collect()
}

/// Every word as a prefix phrase. A word holds letters and digits only, so it cannot end the
/// quotes.
pub(super) fn word_query(words: &[&str]) -> String {
    words.iter().map(|word| format!("\"{word}\"*")).collect::<Vec<_>>().join(" ")
}

/// The blank-separated words of at least three characters without the characters FTS5 reads. A
/// NUL ends a C string inside SQLite and is dropped too (docs/adr/0016).
fn trigram_tokens(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|field| field.chars().filter(|c| !matches!(c, '"' | '(' | ')' | '*' | '^' | ':' | '\0')).collect::<String>())
        .filter(|token| token.chars().count() >= 3)
        .collect()
}

pub(super) fn trigram_query(query: &str) -> String {
    trigram_tokens(query).iter().map(|token| format!("\"{token}\"")).collect::<Vec<_>>().join(" ")
}

/// Any of the first 24 distinct trigrams of the query.
pub(super) fn approximate_query(query: &str) -> String {
    let mut seen = HashSet::new();
    let mut grams = Vec::new();
    'tokens: for token in trigram_tokens(query) {
        let chars: Vec<char> = token.chars().collect();
        for gram in chars.windows(3) {
            let gram: String = gram.iter().collect();
            if seen.insert(gram.clone()) {
                grams.push(format!("\"{gram}\""));
                if grams.len() == MAX_GRAMS {
                    break 'tokens;
                }
            }
        }
    }
    grams.join(" OR ")
}

/// The distinct lowercase words and how often each was asked for, so that a repeated word costs
/// one look.
pub(super) fn counted(words: &[&str]) -> Vec<(String, u32)> {
    let mut counted: Vec<(String, u32)> = Vec::new();
    for word in words {
        let low = text::lower(word);
        match counted.iter_mut().find(|(known, _)| *known == low) {
            Some((_, times)) => *times += 1,
            None => counted.push((low, 1)),
        }
    }
    counted
}

/// The rank of an entry outside the index: every word must be in it, and a word in the label or a
/// keyword counts more than one in the summary or the body.
pub(super) fn matches_old(row: &EntryRow, words: &[(String, u32)]) -> f64 {
    let (label, keywords) = (text::lower(&row.label), text::lower(&row.keywords.join(" ")));
    let (summary, body) = (text::lower(&row.summary), text::lower(&row.body));
    let mut hits = 0.0;
    for (word, times) in words {
        let weight = if label.contains(word.as_str()) || keywords.contains(word.as_str()) {
            10.0
        } else if summary.contains(word.as_str()) {
            4.0
        } else if body.contains(word.as_str()) {
            1.0
        } else {
            return 0.0;
        };
        hits += weight * f64::from(*times);
    }
    hits / (hits + 10.0)
}

/// The text around the first match of the query, of one of its words, or the start of the entry.
pub(super) fn snippet(row: &EntryRow, query: &str) -> String {
    let trimmed = query.trim();
    let mut needles: Vec<String> = (!trimmed.is_empty()).then(|| trimmed.to_owned()).into_iter().collect();
    needles.extend(trigram_tokens(query));
    needles.extend(word_tokens(query).into_iter().map(str::to_owned));
    let keywords = row.keywords.join(", ");
    let fields: Vec<(&str, String)> = [row.summary.as_str(), row.body.as_str(), row.label.as_str(), keywords.as_str()]
        .into_iter()
        .filter(|field| !field.is_empty())
        .map(|field| (field, text::lower(field)))
        .collect();
    let mut tried = HashSet::new();
    for needle in needles {
        let low = text::lower(&needle);
        if !tried.insert(low.clone()) {
            continue;
        }
        for (field, lowered) in &fields {
            if let Some(at) = lowered.find(&low) {
                return window(field, lowered[..at].chars().count());
            }
        }
    }
    start(&row.summary, &row.body)
}

/// 160 characters of `field` around the character `at`.
fn window(field: &str, at: usize) -> String {
    let chars: Vec<char> = field.chars().collect();
    if chars.len() <= SNIPPET_CHARS {
        return field.to_owned();
    }
    let mut begin = at.saturating_sub(SNIPPET_CHARS / 2);
    let end = chars.len().min(begin + SNIPPET_CHARS);
    if end == chars.len() {
        begin = end - SNIPPET_CHARS;
    }
    let mut out = String::new();
    if begin > 0 {
        out.push_str("...");
    }
    out.extend(&chars[begin..end]);
    if end < chars.len() {
        out.push_str("...");
    }
    out
}

fn start(summary: &str, body: &str) -> String {
    let first = match summary.trim() {
        "" => body.trim(),
        summary => summary,
    };
    match first.char_indices().nth(SNIPPET_CHARS) {
        Some((end, _)) => format!("{}...", &first[..end]),
        None => first.to_owned(),
    }
}
