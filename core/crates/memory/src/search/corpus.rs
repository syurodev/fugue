//! The database a session's search runs in: the valid entries of one workspace as the mask leaves
//! them, in tables made as the host's are. The weights of the words, and so the order of what is
//! found, then come from this workspace alone: the host's index takes them from every workspace,
//! and the order would tell a session what another workspace holds. Filling it takes long, so it
//! is kept (`shelf.rs`) and brought up to date where the entries changed.

use std::collections::HashMap;

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::Connection;

use crate::error::{coded, Failure};
use crate::sql::{self, EntryRow};

/// What is made as in the host's database. The index that keeps labels apart is left out: two
/// labels may read the same once masked.
const SCHEMA: [&str; 4] =
    ["workspace_memory_entries", "idx_workspace_memory_entries_fts_rowid", "workspace_memory_fts_words", "workspace_memory_fts_trigram"];
/// Entries put into an index between two looks at the time.
pub(super) const FILL_CHUNK: usize = 50;
/// The words an index collects in memory before it writes them out.
const PENDING_BYTES: usize = 8 << 20;

/// An entry and the mark of what it holds: two that differ in anything differ in their marks.
pub(super) struct Marked {
    pub(super) mark: u64,
    pub(super) row: EntryRow,
}

/// The index of the entries of one workspace, as far as it is filled.
pub(super) struct Corpus {
    pub(super) workspace_id: String,
    conn: Connection,
    /// Each entry it holds: its mark, and its row in the index.
    held: HashMap<String, (u64, i64)>,
    last_rowid: i64,
    /// Entries taken out since it was made. Their words stay until FTS5 merges them away.
    removed: usize,
    /// The memory its database takes.
    pub(super) bytes: usize,
}

/// The statements that make the tables of an index, as `conn`, the host's database, made its own.
pub(super) fn schema(conn: &Connection) -> Result<Vec<String>, Failure> {
    let made = |name: &&str| Ok(conn.query_row("SELECT sql FROM sqlite_master WHERE name = ?1", [name], |row| row.get(0))?);
    SCHEMA.iter().map(made).collect()
}

impl Corpus {
    pub(super) fn new(schema: &[String], workspace_id: String) -> Result<Self, Failure> {
        let conn = fugue_storage::scratch()?;
        for statement in schema {
            conn.execute(statement, [])?;
        }
        // The words of many entries are collected in memory and written as few segments.
        for table in ["workspace_memory_fts_words", "workspace_memory_fts_trigram"] {
            conn.execute(&format!("INSERT INTO {table}({table}, rank) VALUES ('hashsize', {PENDING_BYTES})"), [])?;
        }
        Ok(Self { workspace_id, conn, held: HashMap::new(), last_rowid: 0, removed: 0, bytes: 0 })
    }

    pub(super) fn conn(&mut self) -> &mut Connection {
        &mut self.conn
    }

    #[cfg(test)]
    pub(super) fn removed(&self) -> usize {
        self.removed
    }

    /// How many entries it holds.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.held.len()
    }

    /// What it holds that `rows` do not: entries that changed or are gone.
    fn stale(&self, rows: &[Marked]) -> Vec<(String, i64)> {
        let wanted: HashMap<&str, u64> = rows.iter().map(|marked| (marked.row.id.as_str(), marked.mark)).collect();
        let stale = self.held.iter().filter(|(id, (mark, _))| wanted.get(id.as_str()) != Some(mark));
        stale.map(|(id, (_, at))| (id.clone(), *at)).collect()
    }

    /// Whether a new one serves `rows` better than bringing this one to them: most of what it holds
    /// is stale, or as much was taken out of it as it is to hold.
    pub(super) fn worn(&self, rows: &[Marked]) -> bool {
        let stale = self.stale(rows).len();
        stale > self.held.len() / 2 || self.removed + stale > rows.len()
    }

    /// Takes out what is stale and puts in what it lacks, until all of `rows` are in or `late`
    /// says so, which it is asked after each chunk of either: a later search goes on from there.
    pub(super) fn bring_to(&mut self, rows: &[Marked], mut late: impl FnMut() -> bool) -> Result<(), Failure> {
        let stale = self.stale(rows);
        let lacks = |marked: &&Marked| self.held.get(&marked.row.id).is_none_or(|(mark, _)| *mark != marked.mark);
        let missing: Vec<&Marked> = rows.iter().filter(lacks).collect();
        if stale.is_empty() && missing.is_empty() {
            return Ok(());
        }
        let filling = self.conn.transaction()?;
        let (mut taken, mut stopped) = (0, false);
        for chunk in stale.chunks(FILL_CHUNK) {
            for (id, at) in chunk {
                sql::drop_filled(&filling, id, *at)?;
            }
            taken += chunk.len();
            if (taken < stale.len() || !missing.is_empty()) && late() {
                stopped = true;
                break;
            }
        }
        let mut last = self.last_rowid;
        let mut added = Vec::new();
        for chunk in missing.chunks(FILL_CHUNK).take_while(|_| !stopped) {
            for marked in chunk {
                last += 1;
                sql::fill(&filling, &marked.row, last)?;
                added.push((marked.row.id.clone(), (marked.mark, last)));
            }
            if added.len() < missing.len() && late() {
                break;
            }
        }
        filling.commit()?;
        for (id, _) in &stale[..taken] {
            self.held.remove(id);
        }
        let done = taken == stale.len() && added.len() == missing.len();
        self.held.extend(added);
        self.last_rowid = last;
        self.removed += taken;
        self.bytes = self.size()?;
        if !done {
            return Err(coded(Code::DeadlineExceeded, "workspace memory search is still being prepared; search again"));
        }
        Ok(())
    }

    fn size(&self) -> Result<usize, Failure> {
        let read = |pragma: &str| self.conn.query_row(pragma, [], |row| row.get::<_, i64>(0));
        Ok((read("PRAGMA page_count")? * read("PRAGMA page_size")?).unsigned_abs() as usize)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::entry::{Author, Kind, Validity};

    /// The tables as the migrations make them, in the parts this needs.
    pub(in crate::search) fn tables() -> Vec<String> {
        let entries = "CREATE TABLE workspace_memory_entries (id TEXT PRIMARY KEY, workspace_id, fts_rowid, kind, label, summary, \
                       body, keywords_json, anchors_json, author, verified, validity, invalid_reason, superseded_by, \
                       provenance_json, revision, updated_at)";
        let index = |name| format!("CREATE VIRTUAL TABLE {name} USING fts5(label, keywords_json, summary, body)");
        vec![entries.to_owned(), index("workspace_memory_fts_words"), index("workspace_memory_fts_trigram")]
    }

    /// The entries `from..to`, the mark of each being `mark`.
    pub(in crate::search) fn marked(from: usize, to: usize, mark: u64) -> Vec<Marked> {
        let row = |n: usize| EntryRow {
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
        };
        (from..to).map(|n| Marked { mark, row: row(n) }).collect()
    }

    fn count(corpus: &Corpus, table: &str) -> usize {
        let counted = corpus.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, i64>(0));
        counted.unwrap().unsigned_abs() as usize
    }

    #[test]
    fn a_fill_that_is_late_goes_on_where_it_stopped() {
        let rows = marked(0, 2 * FILL_CHUNK + 1, 1);
        let mut corpus = Corpus::new(&tables(), "ws".to_owned()).unwrap();
        for done in [FILL_CHUNK, 2 * FILL_CHUNK] {
            let late = corpus.bring_to(&rows, || true).unwrap_err();
            assert_eq!(late.code(), Code::DeadlineExceeded);
            assert_eq!((corpus.held(), count(&corpus, "workspace_memory_fts_words")), (done, done));
        }
        corpus.bring_to(&rows, || true).unwrap();
        assert_eq!(corpus.held(), rows.len());
        assert!(corpus.bytes > 0);
        corpus.bring_to(&rows, || panic!("nothing to do")).unwrap();
    }

    #[test]
    fn a_removal_that_is_late_goes_on_where_it_stopped() {
        let mut corpus = Corpus::new(&tables(), "ws".to_owned()).unwrap();
        corpus.bring_to(&marked(0, 2 * FILL_CHUNK + 1, 1), || false).unwrap();
        // All of them changed: nothing is put in before the old ones are out.
        let changed = marked(0, 2 * FILL_CHUNK + 1, 2);
        for left in [FILL_CHUNK + 1, 1] {
            let late = corpus.bring_to(&changed, || true).unwrap_err();
            assert_eq!(late.code(), Code::DeadlineExceeded);
            assert_eq!((corpus.held(), count(&corpus, "workspace_memory_fts_words")), (left, left));
        }
        while corpus.bring_to(&changed, || true).is_err() {}
        assert_eq!((corpus.held(), corpus.removed), (changed.len(), changed.len()));
    }

    #[test]
    fn what_changed_or_is_gone_leaves_the_index() {
        let mut corpus = Corpus::new(&tables(), "ws".to_owned()).unwrap();
        corpus.bring_to(&marked(0, 10, 1), || false).unwrap();
        // Entry 0 is gone, entry 1 changed and entry 10 is new.
        let mut rows = marked(1, 11, 1);
        rows[0].mark = 2;
        assert!(!corpus.worn(&rows));
        corpus.bring_to(&rows, || false).unwrap();
        for table in ["workspace_memory_entries", "workspace_memory_fts_words", "workspace_memory_fts_trigram"] {
            assert_eq!(count(&corpus, table), 10, "{table}");
        }
        assert_eq!((corpus.held(), corpus.removed), (10, 2));
    }

    #[test]
    fn an_index_mostly_stale_or_long_updated_is_made_anew() {
        let mut corpus = Corpus::new(&tables(), "ws".to_owned()).unwrap();
        corpus.bring_to(&marked(0, 10, 1), || false).unwrap();
        let changed = |many: usize| {
            let mut rows = marked(0, 10, 1);
            rows.iter_mut().take(many).for_each(|marked| marked.mark = 2);
            rows
        };
        assert!(!corpus.worn(&changed(5)));
        assert!(corpus.worn(&changed(6)));
        // As much was taken out as it holds: a few at a time add up.
        corpus.removed = 8;
        assert!(!corpus.worn(&changed(2)));
        assert!(corpus.worn(&changed(3)));
        // Entries it lacks, as after a fill that was late, do not count.
        assert!(!corpus.worn(&marked(0, 100, 1)));
    }
}
