//! The database a masked search runs in: the entries of one workspace as the mask leaves them, in
//! tables made as the host's are. What a search finds, how many and in which order then depends on
//! the masked text alone, also through the weights of the words, which the host's index takes from
//! every workspace.

use fugue_storage::rusqlite::Connection;

use super::{candidates, limit, Candidates, SearchInput};
use crate::entry::Validity;
use crate::error::Failure;
use crate::read::{self, ListFilter};
use crate::sql::{self, EntryRow};
use crate::store::{blocking, Memory};

/// What is made as in the host's database. The index that keeps labels apart is left out: two
/// labels may read the same once masked.
const SCHEMA: [&str; 4] =
    ["workspace_memory_entries", "idx_workspace_memory_entries_fts_rowid", "workspace_memory_fts_words", "workspace_memory_fts_trigram"];

fn schema(conn: &Connection) -> Result<Vec<String>, Failure> {
    let made = |name: &&str| Ok(conn.query_row("SELECT sql FROM sqlite_master WHERE name = ?1", [name], |row| row.get(0))?);
    SCHEMA.iter().map(made).collect()
}

fn of(schema: &[String], rows: &[EntryRow]) -> Result<Connection, Failure> {
    let mut conn = fugue_storage::scratch()?;
    let filling = conn.transaction()?;
    for statement in schema {
        filling.execute(statement, [])?;
    }
    for row in rows {
        sql::insert(&filling, row)?;
        if row.validity == Validity::Valid {
            sql::index(&filling, &row.id)?;
        }
    }
    filling.commit()?;
    Ok(conn)
}

impl Memory {
    /// [`candidates`] over the masked entries. Only the rows are read on the database thread.
    pub(super) async fn masked_candidates(
        &self,
        input: SearchInput,
        word_match: String,
        trigram_match: String,
    ) -> Result<(Candidates, bool), Failure> {
        let every = input.include_invalid || input.validity.is_some_and(|validity| validity != Validity::Valid);
        let filter =
            ListFilter { workspace_id: input.workspace_id.clone(), validity: (!every).then_some(Validity::Valid), ..ListFilter::default() };
        let (schema, mut rows) = self.db(move |_, conn| Ok((schema(conn)?, read::rows(conn, &filter)?))).await?;
        let memory = self.clone();
        blocking(move || {
            rows.iter_mut().for_each(|row| memory.mask_row(row));
            let mut corpus = of(&schema, &rows)?;
            let most = memory.parts.limits.search_time;
            limit::within(&mut corpus, most, |conn| candidates(conn, &input, &word_match, &trigram_match))
        })
        .await?
    }
}
