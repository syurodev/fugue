//! The database a masked search runs in: the valid entries of one workspace as the mask leaves
//! them, in tables made as the host's are. What a search finds, how many and in which order then
//! depends on the masked text alone, also through the weights of the words, which the host's index
//! takes from every workspace. It is used only when the mask changed one of those entries, takes
//! long to fill, and is kept while the masked entries stay what they are and the vault is unlocked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::{params, Connection};

use super::{candidates, limit, match_old, terms, Candidates, SearchInput};
use crate::entry::{Kind, Validity};
use crate::error::{coded, Failure};
use crate::read::{self, ListFilter};
use crate::sql::{self, EntryRow};
use crate::store::{blocking, Memory};
use crate::text;

/// What is made as in the host's database. The index that keeps labels apart is left out: two
/// labels may read the same once masked.
const SCHEMA: [&str; 4] =
    ["workspace_memory_entries", "idx_workspace_memory_entries_fts_rowid", "workspace_memory_fts_words", "workspace_memory_fts_trigram"];
/// How many indexes are kept, and how much masked text they may be made of together. The one used
/// last stays whatever its size.
const MAX_KEPT: usize = 4;
const MAX_KEPT_BYTES: usize = 24 << 20;
/// Entries put into an index between two looks at the time.
const FILL_CHUNK: usize = 50;
/// The words an index collects in memory before it writes them out.
const PENDING_BYTES: usize = 8 << 20;
/// Entries no longer valid that one call on the database thread reads.
const OLD_PIECE: usize = 200;

/// The index of the masked entries of one workspace, as far as it is filled.
struct Corpus {
    workspace_id: String,
    rows: Vec<EntryRow>,
    conn: Connection,
    filled: usize,
}

impl Corpus {
    fn new(schema: &[String], workspace_id: String, rows: Vec<EntryRow>) -> Result<Self, Failure> {
        let conn = fugue_storage::scratch()?;
        for statement in schema {
            conn.execute(statement, [])?;
        }
        // Filled once and then only read: the words are collected in memory and written as few
        // segments, not merged again and again.
        for table in ["workspace_memory_fts_words", "workspace_memory_fts_trigram"] {
            conn.execute(&format!("INSERT INTO {table}({table}, rank) VALUES ('hashsize', {PENDING_BYTES})"), [])?;
        }
        Ok(Self { workspace_id, rows, conn, filled: 0 })
    }

    /// Goes on filling until every row is in or `late` says so, which it is asked after each
    /// chunk: a later search goes on from there.
    fn fill(&mut self, mut late: impl FnMut() -> bool) -> Result<(), Failure> {
        let filling = self.conn.transaction()?;
        let mut filled = self.filled;
        while filled < self.rows.len() {
            let end = self.rows.len().min(filled + FILL_CHUNK);
            for (at, row) in (filled..end).zip(&self.rows[filled..end]) {
                sql::fill(&filling, row, at as i64 + 1)?;
            }
            filled = end;
            if filled < self.rows.len() && late() {
                break;
            }
        }
        filling.commit()?;
        self.filled = filled;
        if filled < self.rows.len() {
            return Err(coded(Code::DeadlineExceeded, "workspace memory search is still being prepared; search again"));
        }
        Ok(())
    }

    /// The masked text it is made of.
    fn bytes(&self) -> usize {
        let text =
            |row: &EntryRow| row.label.len() + row.summary.len() + row.body.len() + row.keywords.iter().map(String::len).sum::<usize>();
        self.rows.iter().map(text).sum()
    }
}

#[derive(Default)]
struct Shelf {
    /// How often everything was dropped.
    forgotten: u64,
    /// The one used last is last.
    kept: Vec<Corpus>,
}

/// The masked indexes kept between searches. A clone is the same shelf.
#[derive(Clone, Default)]
pub struct MaskedIndexes(Arc<Mutex<Shelf>>);

impl MaskedIndexes {
    fn shelf(&self) -> MutexGuard<'_, Shelf> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops every index, and what a search that runs now would keep.
    pub fn forget(&self) {
        let kept = {
            let mut shelf = self.shelf();
            shelf.forgotten += 1;
            std::mem::take(&mut shelf.kept)
        };
        drop(kept);
    }

    /// How many indexes are kept.
    pub fn count(&self) -> usize {
        self.shelf().kept.len()
    }

    fn forgotten(&self) -> u64 {
        self.shelf().forgotten
    }

    fn take(&self, workspace_id: &str) -> Option<Corpus> {
        let mut shelf = self.shelf();
        let at = shelf.kept.iter().position(|corpus| corpus.workspace_id == workspace_id)?;
        Some(shelf.kept.remove(at))
    }

    /// Keeps `corpus`, unless everything was dropped since `forgotten` was read.
    fn keep(&self, forgotten: u64, corpus: Corpus) {
        let mut dropped = Vec::new();
        {
            let mut shelf = self.shelf();
            if shelf.forgotten != forgotten {
                return;
            }
            dropped.extend(shelf.kept.iter().position(|kept| kept.workspace_id == corpus.workspace_id).map(|at| shelf.kept.remove(at)));
            shelf.kept.push(corpus);
            while shelf.kept.len() > 1
                && (shelf.kept.len() > MAX_KEPT || shelf.kept.iter().map(Corpus::bytes).sum::<usize>() > MAX_KEPT_BYTES)
            {
                dropped.push(shelf.kept.remove(0));
            }
        }
        drop(dropped);
    }
}

fn schema(conn: &Connection) -> Result<Vec<String>, Failure> {
    let made = |name: &&str| Ok(conn.query_row("SELECT sql FROM sqlite_master WHERE name = ?1", [name], |row| row.get(0))?);
    SCHEMA.iter().map(made).collect()
}

/// The ids of the entries no longer valid, the last written first and at most `most`.
fn old_ids(conn: &Connection, workspace_id: &str, kind: Option<Kind>, most: usize) -> Result<Vec<String>, Failure> {
    let mut statement = conn.prepare(
        "SELECT id FROM workspace_memory_entries WHERE workspace_id = ?1 AND validity != 'valid' AND (?2 = '' OR kind = ?2) \
         ORDER BY updated_at DESC, id ASC LIMIT ?3",
    )?;
    let kind = kind.map_or("", Kind::as_str);
    let ids = statement.query_map(params![workspace_id, kind, most as i64], |row| row.get(0))?;
    Ok(ids.collect::<Result<_, _>>()?)
}

/// The entries of `rows` that are still valid and are not among `looked_at`: written since.
fn written_since(found: &Candidates, looked_at: &[EntryRow]) -> bool {
    let by_id: HashMap<&str, &EntryRow> = looked_at.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut valid = found.values().filter(|found| found.row.validity == Validity::Valid);
    valid.any(|found| by_id.get(found.row.id.as_str()).is_none_or(|row| **row != found.row))
}

impl Memory {
    /// The indexes of the masked searches of this memory and its clones.
    pub fn masked_indexes(&self) -> MaskedIndexes {
        self.indexes.clone()
    }

    /// [`candidates`] for a memory that masks. Every entry looked at is masked first. The host's
    /// index answers when the mask changed no valid entry; else one of the masked entries does.
    pub(super) async fn masked_candidates(
        &self,
        input: SearchInput,
        word_match: String,
        trigram_match: String,
    ) -> Result<(Candidates, bool), Failure> {
        let forgotten = self.indexes.forgotten();
        let filter = ListFilter { workspace_id: input.workspace_id.clone(), validity: Some(Validity::Valid), ..ListFilter::default() };
        let (schema, mut rows) = self.db(move |_, conn| Ok((schema(conn)?, read::rows(conn, &filter)?))).await?;
        let mut old = if input.wants_old() { self.old_rows(&input).await? } else { Vec::new() };
        let memory = self.clone();
        let words: Vec<String> = terms(&input.query).into_iter().map(text::lower).collect();
        let (rows, matched, changed) = blocking(move || {
            let changed = rows.iter_mut().fold(false, |changed, row| memory.mask_row(row) | changed);
            let mut matched = Candidates::new();
            for mut row in old.drain(..) {
                memory.mask_row(&mut row);
                match_old(row, &words, &mut matched);
            }
            (rows, matched, changed)
        })
        .await?;
        let most = self.parts.limits.search_time;
        if !changed {
            drop(self.indexes.take(&input.workspace_id));
            let (asked, word, trigram, seeded) = (input.clone(), word_match.clone(), trigram_match.clone(), matched.clone());
            let (found, approximate) =
                self.db(move |_, conn| limit::within(conn, most, |conn| candidates(conn, &asked, &word, &trigram, Some(seeded)))).await?;
            // A write since the rows were read may hold a protected value, and its match alone
            // would tell that: then only what was looked at is searched, below.
            if !written_since(&found, &rows) {
                return Ok((found, approximate));
            }
        }
        let indexes = self.indexes.clone();
        blocking(move || {
            let mut corpus = match indexes.take(&input.workspace_id).filter(|corpus| corpus.rows == rows) {
                Some(corpus) => corpus,
                None => Corpus::new(&schema, input.workspace_id.clone(), rows)?,
            };
            let started = Instant::now();
            let answer = corpus.fill(|| started.elapsed() >= most).and_then(|()| {
                limit::within(&mut corpus.conn, most, |conn| candidates(conn, &input, &word_match, &trigram_match, Some(matched)))
            });
            indexes.keep(forgotten, corpus);
            answer
        })
        .await?
    }

    /// The entries no longer valid a masked search looks at, read in pieces so that the database
    /// thread is free between them.
    async fn old_rows(&self, input: &SearchInput) -> Result<Vec<EntryRow>, Failure> {
        let (workspace_id, kind, most) = (input.workspace_id.clone(), input.kind, self.parts.limits.old_entries_searched);
        let ids = self.db(move |_, conn| old_ids(conn, &workspace_id, kind, most)).await?;
        let mut rows = Vec::with_capacity(ids.len());
        for piece in ids.chunks(OLD_PIECE) {
            let (workspace_id, piece) = (input.workspace_id.clone(), piece.to_vec());
            rows.extend(self.db(move |_, conn| read::old_by_id(conn, &workspace_id, &piece)).await?);
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Author;

    fn row(n: usize) -> EntryRow {
        EntryRow {
            id: format!("e{n}"),
            workspace_id: "ws".to_owned(),
            kind: Kind::Note,
            label: format!("label {n}"),
            summary: "s".to_owned(),
            body: "b".to_owned(),
            keywords: Vec::new(),
            anchors: Vec::new(),
            author: Author::User,
            verified: false,
            validity: Validity::Valid,
            invalid_reason: String::new(),
            superseded_by: String::new(),
            provenance: Default::default(),
            revision: 1,
            updated_at: 0,
        }
    }

    /// The tables as the migrations make them, in the parts this needs.
    fn tables() -> Vec<String> {
        let entries = "CREATE TABLE workspace_memory_entries (id TEXT PRIMARY KEY, workspace_id, fts_rowid, kind, label, summary, \
                       body, keywords_json, anchors_json, author, verified, validity, invalid_reason, superseded_by, \
                       provenance_json, revision, updated_at)";
        let index = |name| format!("CREATE VIRTUAL TABLE {name} USING fts5(label, keywords_json, summary, body)");
        vec![entries.to_owned(), index("workspace_memory_fts_words"), index("workspace_memory_fts_trigram")]
    }

    fn corpus(workspace_id: &str, rows: usize) -> Corpus {
        Corpus::new(&tables(), workspace_id.to_owned(), (0..rows).map(row).collect()).unwrap()
    }

    fn filled(corpus: &Corpus) -> i64 {
        corpus.conn.query_row("SELECT COUNT(*) FROM workspace_memory_fts_words", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_fill_that_is_late_goes_on_where_it_stopped() {
        let mut corpus = corpus("ws", 2 * FILL_CHUNK + 1);
        for done in [FILL_CHUNK, 2 * FILL_CHUNK] {
            let late = corpus.fill(|| true).unwrap_err();
            assert_eq!(late.code(), Code::DeadlineExceeded);
            assert_eq!(filled(&corpus), done as i64);
        }
        corpus.fill(|| true).unwrap();
        assert_eq!(filled(&corpus), 2 * FILL_CHUNK as i64 + 1);
        corpus.fill(|| true).unwrap();
    }

    #[test]
    fn the_shelf_keeps_the_last_used_and_nothing_across_a_forget() {
        let indexes = MaskedIndexes::default();
        let start = indexes.forgotten();
        for n in 0..=MAX_KEPT {
            indexes.keep(start, corpus(&format!("ws{n}"), 1));
        }
        assert_eq!(indexes.count(), MAX_KEPT);
        assert!(indexes.take("ws0").is_none() && indexes.take("ws1").is_some());
        // One larger than all may hold together stays, alone.
        let mut large = corpus("large", 1);
        large.rows[0].body = "x".repeat(MAX_KEPT_BYTES + 1);
        indexes.keep(start, large);
        assert_eq!(indexes.count(), 1);
        // What a search took before a forget is not put back after it.
        let taken = indexes.take("large").unwrap();
        indexes.forget();
        indexes.keep(start, taken);
        assert_eq!(indexes.count(), 0);
        indexes.keep(indexes.forgotten(), corpus("ws", 1));
        assert_eq!(indexes.count(), 1);
    }
}
