//! The search of a session, over a memory that masks: every entry looked at is masked first, and
//! the index of its own workspace answers (`corpus.rs`).

use std::time::Instant;

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::{params, Connection};

use super::corpus::{schema, Corpus, Marked};
use super::{candidates, limit, match_old, terms, Candidates, MaskedIndexes, SearchInput};
use crate::entry::{Kind, Validity};
use crate::error::{coded, Failure};
use crate::read::{self, ListFilter};
use crate::sql::EntryRow;
use crate::store::{blocking, Memory};
use crate::text;

/// Entries no longer valid that one call on the database thread reads.
const OLD_PIECE: usize = 200;

/// What a session's search found.
pub(super) struct Searched {
    pub(super) candidates: Candidates,
    pub(super) approximate: bool,
    /// Set when there were more entries no longer valid than were looked at: how many were.
    pub(super) old_cut: Option<usize>,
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

impl Memory {
    /// The indexes of the session searches of this memory and its clones.
    pub fn masked_indexes(&self) -> MaskedIndexes {
        self.indexes.clone()
    }

    /// [`candidates`] for a memory that masks.
    pub(super) async fn masked_candidates(
        &self,
        input: SearchInput,
        word_match: String,
        trigram_match: String,
    ) -> Result<Searched, Failure> {
        // Read before the wait: a lock from here on keeps what this search fills off the shelf.
        let forgotten = self.admitted.unwrap_or_else(|| self.indexes.forgotten());
        // Before the entries are read, so that a search that waits holds no copy of them.
        let (turn, most, started) = (self.indexes.turn(&input.workspace_id), self.parts.limits.search_time, Instant::now());
        let Ok(turn) = tokio::time::timeout(most, turn.lock_owned()).await else {
            return Err(coded(Code::DeadlineExceeded, "workspace memory search is still being prepared; search again"));
        };
        let filter = ListFilter { workspace_id: input.workspace_id.clone(), validity: Some(Validity::Valid), ..ListFilter::default() };
        let (schema, rows) = self.db(move |_, conn| Ok((schema(conn)?, read::rows(conn, &filter)?))).await?;
        let (old, old_cut) = if input.wants_old() { self.old_rows(&input).await? } else { (Vec::new(), None) };
        let memory = self.clone();
        let found = blocking(move || {
            let indexes = &memory.indexes;
            let rows: Vec<Marked> = rows
                .into_iter()
                .map(|mut row| {
                    memory.mask_row(&mut row);
                    Marked { mark: indexes.mark(&row), row }
                })
                .collect();
            let words: Vec<String> = terms(&input.query).into_iter().map(text::lower).collect();
            let mut matched = Candidates::new();
            for mut row in old {
                memory.mask_row(&mut row);
                match_old(row, &words, &mut matched);
            }
            let mut corpus = match indexes.take(&input.workspace_id).filter(|corpus| !corpus.worn(&rows)) {
                Some(corpus) => corpus,
                None => Corpus::new(&schema, input.workspace_id.clone())?,
            };
            let answer = corpus.bring_to(&rows, || started.elapsed() >= most).and_then(|()| {
                limit::within(corpus.conn(), most, |conn| candidates(conn, &input, &word_match, &trigram_match, Some(matched)))
            });
            // One that failed for another reason may hold anything: the next search makes a new one.
            if answer.as_ref().err().is_none_or(|err: &Failure| err.code() == Code::DeadlineExceeded) {
                indexes.keep(forgotten, corpus);
            }
            // The turn goes with the work, also when the caller is gone.
            drop(turn);
            answer
        })
        .await?;
        let (candidates, approximate) = found?;
        Ok(Searched { candidates, approximate, old_cut })
    }

    /// The entries no longer valid a session's search looks at, read in pieces so that the
    /// database thread is free between them; and how many, when there are more.
    async fn old_rows(&self, input: &SearchInput) -> Result<(Vec<EntryRow>, Option<usize>), Failure> {
        let (workspace_id, kind, most) = (input.workspace_id.clone(), input.kind, self.parts.limits.old_entries_searched);
        let mut ids = self.db(move |_, conn| old_ids(conn, &workspace_id, kind, most + 1)).await?;
        let cut = (ids.len() > most).then_some(most);
        ids.truncate(most);
        let mut rows = Vec::with_capacity(ids.len());
        for piece in ids.chunks(OLD_PIECE) {
            let (workspace_id, piece) = (input.workspace_id.clone(), piece.to_vec());
            rows.extend(self.db(move |_, conn| read::old_by_id(conn, &workspace_id, &piece)).await?);
        }
        Ok((rows, cut))
    }
}
