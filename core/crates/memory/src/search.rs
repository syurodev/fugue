//! Keyword search over one workspace: a word index and a trigram index, weighted and boosted as
//! the Go host ranks them, with an approximate trigram fallback. The query is untrusted: it never
//! reaches the index as syntax, and its size, its terms and the time it takes are bounded.

use std::collections::HashMap;

use fugue_storage::rusqlite::{params_from_iter, types::Value, Connection};

use crate::entry::{Author, Freshness, Kind, Validity};
use crate::error::{invalid, Failure};
use crate::sql::{EntryRow, COLUMNS};
use crate::store::{blocking, require, Memory};
use crate::text;

/// The index a session searches.
mod corpus;

/// How long the database thread may spend on one search.
mod limit;
/// What the query turns into, and the snippets.
mod matching;
/// A session's search.
mod session;
/// The kept indexes.
mod shelf;

use matching::{approximate_query, matches_old, snippet, terms, trigram_query, word_query};
pub use shelf::MaskedIndexes;

const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 30;
const APPROXIMATE_LIMIT: usize = 5;
/// The longest query. The Go host has no limit (docs/adr/0016).
const MAX_QUERY_BYTES: usize = 4 * 1024;

/// A search of one workspace.
#[derive(Debug, Clone, Default)]
pub struct SearchInput {
    /// The workspace.
    pub workspace_id: String,
    /// The words.
    pub query: String,
    /// Only this kind.
    pub kind: Option<Kind>,
    /// Also entries that are no longer valid.
    pub include_invalid: bool,
    /// The most results; zero is ten.
    pub limit: usize,
    /// Only verified or only unverified entries.
    pub verified: Option<bool>,
    /// Only this author.
    pub author: Option<Author>,
    /// Only this validity.
    pub validity: Option<Validity>,
}

impl SearchInput {
    /// Whether entries that are no longer valid may be among the results.
    fn wants_old(&self) -> bool {
        self.include_invalid || self.validity.is_some_and(|validity| validity != Validity::Valid)
    }
}

/// One match.
#[derive(Clone)]
pub struct SearchResult {
    /// The entry.
    pub id: String,
    /// Its label.
    pub label: String,
    /// Its kind.
    pub kind: Kind,
    /// Its summary.
    pub summary: String,
    /// The text around the first match.
    pub snippet: String,
    /// Who wrote it.
    pub author: Author,
    /// Whether a person stands behind it.
    pub verified: bool,
    /// What its anchored files are now.
    pub freshness: Freshness,
    /// Its revision.
    pub revision: u64,
    /// Where it is in its life.
    pub validity: Validity,
    /// Found by the fallback only.
    pub approximate: bool,
    /// The rank.
    pub score: f64,
}

/// The matches, the best first.
#[derive(Clone, Default)]
pub struct SearchResults {
    /// At most the limit.
    pub results: Vec<SearchResult>,
    /// Nothing matched the words themselves.
    pub approximate: bool,
    /// A session's search looked at this many entries no longer valid, the last written ones, and
    /// there are more.
    pub old_cut: Option<usize>,
}

#[derive(Clone)]
struct Found {
    row: EntryRow,
    word: f64,
    trigram: f64,
    old: f64,
}

type Candidates = HashMap<String, Found>;

#[derive(Clone, Copy)]
enum Index {
    Words,
    Trigram,
}

impl Memory {
    /// The entries of the workspace that match the query.
    pub async fn search(&self, input: SearchInput) -> Result<SearchResults, Failure> {
        require(&[&input.workspace_id], "workspace_id is required")?;
        if input.query.len() > MAX_QUERY_BYTES {
            return Err(invalid("memory search query is too long"));
        }
        let (word_match, trigram_match) = (word_query(&terms(&input.query)), trigram_query(&input.query));
        if word_match.is_empty() && trigram_match.is_empty() {
            return Ok(SearchResults::default());
        }
        let query = input.query.clone();
        let limit = match input.limit {
            0 => DEFAULT_LIMIT,
            limit => limit.min(MAX_LIMIT),
        };
        let workspace_id = input.workspace_id.clone();
        let (found, approximate, old_cut) = match self.mask {
            Some(_) => {
                let found = self.masked_candidates(input, word_match, trigram_match).await?;
                (found.candidates, found.approximate, found.old_cut)
            }
            None => {
                let (found, approximate) = self
                    .db(move |memory, conn| {
                        let most = memory.parts.limits.search_time;
                        limit::within(conn, most, |conn| candidates(conn, &input, &word_match, &trigram_match, None))
                    })
                    .await?;
                (found, approximate, None)
            }
        };
        let anchored = found.values().any(|found| !found.row.anchors.is_empty());
        let mut files = self.open_if(anchored, &workspace_id).await;
        let limit = if approximate { limit.min(APPROXIMATE_LIMIT) } else { limit };
        let approximate = approximate && !found.is_empty();
        blocking(move || {
            let mut ranked: Vec<(f64, Freshness, Found)> = found
                .into_values()
                .map(|found| {
                    let freshness = files.status(&found.row.anchors).1;
                    (score(&found, freshness), freshness, found)
                })
                .collect();
            ranked.sort_by(|(a_score, _, a), (b_score, _, b)| {
                b_score
                    .total_cmp(a_score)
                    .then_with(|| b.row.verified.cmp(&a.row.verified))
                    .then_with(|| b.row.updated_at.cmp(&a.row.updated_at))
                    .then_with(|| a.row.id.cmp(&b.row.id))
            });
            ranked.truncate(limit);
            // Snippets are built for the returned entries only.
            let results = ranked
                .into_iter()
                .map(|(score, freshness, found)| SearchResult {
                    snippet: snippet(&found.row, &query),
                    id: found.row.id,
                    label: found.row.label,
                    kind: found.row.kind,
                    summary: found.row.summary,
                    author: found.row.author,
                    verified: found.row.verified,
                    freshness,
                    revision: found.row.revision,
                    validity: found.row.validity,
                    approximate,
                    score,
                })
                .collect();
            SearchResults { results, approximate, old_cut }
        })
        .await
    }
}

/// The matching rows, and whether they come from the fallback. `old` holds the matches among the
/// entries no longer valid; `None` looks for them in `conn`.
fn candidates(
    conn: &Connection,
    input: &SearchInput,
    word_match: &str,
    trigram_match: &str,
    old: Option<Candidates>,
) -> Result<(Candidates, bool), Failure> {
    let mut found = match old {
        Some(matched) => matched,
        None => stored_old(conn, input)?,
    };
    if !word_match.is_empty() {
        search_index(conn, Index::Words, input, word_match, &mut found)?;
    }
    if !trigram_match.is_empty() {
        search_index(conn, Index::Trigram, input, trigram_match, &mut found)?;
    }
    filter(&mut found, input);
    if !found.is_empty() {
        return Ok((found, false));
    }
    let approximate = approximate_query(&input.query);
    if !approximate.is_empty() {
        search_index(conn, Index::Trigram, input, &approximate, &mut found)?;
        filter(&mut found, input);
    }
    Ok((found, true))
}

fn filter(found: &mut Candidates, input: &SearchInput) {
    found.retain(|_, found| {
        input.verified.is_none_or(|verified| found.row.verified == verified)
            && input.author.is_none_or(|author| found.row.author == author)
            && input.validity.is_none_or(|validity| found.row.validity == validity)
    });
}

/// The BM25 rank, which is lower for better matches, as a number between 0 and 1.
fn normalize(raw: f64) -> f64 {
    let size = (-raw).max(0.0);
    (size + 0.25) / (size + 1.25)
}

fn score(found: &Found, freshness: Freshness) -> f64 {
    let mut score = 0.65 * found.word + 0.35 * found.trigram + found.old;
    if found.row.verified {
        score *= 1.20;
    }
    match freshness {
        Freshness::Fresh => score *= 1.10,
        Freshness::Stale => score *= 0.90,
        Freshness::Unknown => {}
    }
    score
}

fn search_index(conn: &Connection, index: Index, input: &SearchInput, matching: &str, found: &mut Candidates) -> Result<(), Failure> {
    let table = match index {
        Index::Words => "workspace_memory_fts_words",
        Index::Trigram => "workspace_memory_fts_trigram",
    };
    let mut sql = format!(
        "SELECT {COLUMNS}, bm25({table}, 10.0, 10.0, 4.0, 1.0) FROM {table} \
         JOIN workspace_memory_entries e ON e.fts_rowid = {table}.rowid \
         WHERE e.workspace_id = ? AND e.validity = 'valid' AND {table} MATCH ?"
    );
    let mut values = vec![Value::Text(input.workspace_id.clone()), Value::Text(matching.to_owned())];
    if let Some(kind) = input.kind {
        sql.push_str(" AND e.kind = ?");
        values.push(Value::Text(kind.as_str().to_owned()));
    }
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values), |row| Ok((EntryRow::read(row)?, row.get::<_, f64>(16)?)))?;
    for row in rows {
        let (row, rank) = row?;
        let rank = normalize(rank);
        let entry = found.entry(row.id.clone()).or_insert_with(|| Found { row, word: 0.0, trigram: 0.0, old: 0.0 });
        match index {
            Index::Words => entry.word = entry.word.max(rank),
            Index::Trigram => entry.trigram = entry.trigram.max(rank),
        }
    }
    Ok(())
}

/// The entries that are no longer valid are not in the index: they are matched in place.
fn match_old(row: EntryRow, words: &[String], found: &mut Candidates) {
    let old = matches_old(&row, words);
    if old > 0.0 {
        found.entry(row.id.clone()).or_insert_with(|| Found { row, word: 0.0, trigram: 0.0, old });
    }
}

fn stored_old(conn: &Connection, input: &SearchInput) -> Result<Candidates, Failure> {
    let mut found = Candidates::new();
    let words: Vec<String> = terms(&input.query).into_iter().map(text::lower).collect();
    if words.is_empty() || !input.wants_old() {
        return Ok(found);
    }
    let mut sql = format!("SELECT {COLUMNS} FROM workspace_memory_entries e WHERE e.workspace_id = ? AND e.validity != 'valid'");
    let mut values = vec![Value::Text(input.workspace_id.clone())];
    if let Some(kind) = input.kind {
        sql.push_str(" AND e.kind = ?");
        values.push(Value::Text(kind.as_str().to_owned()));
    }
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values), EntryRow::read)?;
    for row in rows {
        match_old(row?, &words, &mut found);
    }
    Ok(found)
}
