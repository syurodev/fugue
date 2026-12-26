//! The writes: add, update, invalidate, restore and verify. Each is one transaction that checks,
//! changes the row and its index, and adds the history row. The files of anchors are hashed before
//! it starts.

use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};

use crate::checks::{check, Candidate};
use crate::entry::{
    AddInput, Anchor, AnchorInput, Author, Entry, InvalidateInput, Operation, RestoreInput, UpdateInput, Validity, VerifyInput,
    WrittenEvent,
};
use crate::error::{coded, conflict, internal, invalid, label_taken, limit_reached, rate_limited, Failure};
use crate::sql::{self, EntryRow};
use crate::store::{blocking, require, Memory};
use crate::text;

/// What the database checks of one write look at.
pub(crate) struct Gate {
    pub(crate) workspace_id: String,
    pub(crate) entry_id: String,
    pub(crate) session_id: String,
    /// The label of a write that checks content.
    pub(crate) label: Option<String>,
}

impl Memory {
    /// Creates an entry.
    pub async fn add(&self, input: AddInput) -> Result<Entry, Failure> {
        require(&[&input.workspace_id], "workspace_id is required")?;
        check(&*self.parts.scanner, &content_candidate(&input))?;
        let anchors = self.hash_anchors(&input.workspace_id, &input.anchors).await?;
        let gate = Gate::content(&input, "");
        self.write(Operation::Add, gate, move |memory, conn| {
            let row = EntryRow {
                id: memory.new_id()?,
                workspace_id: input.workspace_id,
                kind: input.kind.ok_or_else(|| invalid("invalid workspace memory kind"))?,
                label: input.label,
                summary: input.summary,
                body: input.body,
                keywords: input.keywords,
                anchors,
                author: input.author,
                verified: input.author == Author::User,
                validity: Validity::Valid,
                invalid_reason: String::new(),
                superseded_by: String::new(),
                provenance: input.provenance,
                revision: 1,
                updated_at: memory.now().millis(),
            };
            sql::insert(conn, &row)?;
            sql::index(conn, &row.id)?;
            Ok(row)
        })
        .await
    }

    /// Replaces the content of an entry.
    pub async fn update(&self, input: UpdateInput) -> Result<Entry, Failure> {
        let UpdateInput { id, expected_revision, content } = input;
        require(&[&content.workspace_id, &id], "workspace_id and id are required")?;
        require_revision(expected_revision)?;
        check(&*self.parts.scanner, &content_candidate(&content))?;
        let anchors = self.hash_anchors(&content.workspace_id, &content.anchors).await?;
        let gate = Gate::content(&content, &id);
        self.write(Operation::Update, gate, move |memory, conn| {
            let current = load_at(conn, &content.workspace_id, &id, expected_revision)?;
            sql::unindex(conn, &content.workspace_id, &id)?;
            let next = EntryRow {
                kind: content.kind.ok_or_else(|| invalid("invalid workspace memory kind"))?,
                label: content.label,
                summary: content.summary,
                body: content.body,
                keywords: content.keywords,
                anchors,
                author: content.author,
                verified: content.author == Author::User,
                validity: Validity::Valid,
                invalid_reason: String::new(),
                superseded_by: String::new(),
                provenance: content.provenance,
                revision: current.revision + 1,
                updated_at: memory.now().millis(),
                ..current
            };
            sql::update(conn, &next)?;
            sql::index(conn, &next.id)?;
            Ok(next)
        })
        .await
    }

    /// Marks an entry invalid or superseded. It stays in the database.
    pub async fn invalidate(&self, input: InvalidateInput) -> Result<Entry, Failure> {
        require(&[&input.workspace_id, &input.id], "workspace_id and id are required")?;
        require_revision(input.expected_revision)?;
        require(&[&input.reason], "invalidation reason is required")?;
        let candidate = Candidate { invalid_reason: &input.reason, superseded_by: &input.superseded_by, ..Candidate::default() };
        check(&*self.parts.scanner, &candidate)?;
        let gate = Gate {
            workspace_id: input.workspace_id.clone(),
            entry_id: input.id.clone(),
            session_id: input.provenance.session_id.clone(),
            label: None,
        };
        self.write(Operation::Invalidate, gate, move |memory, conn| {
            let current = load_at(conn, &input.workspace_id, &input.id, input.expected_revision)?;
            sql::unindex(conn, &input.workspace_id, &input.id)?;
            let validity = if text::blank(&input.superseded_by) { Validity::Invalid } else { Validity::Superseded };
            let next = EntryRow {
                author: input.author,
                verified: input.author == Author::User,
                validity,
                invalid_reason: input.reason,
                superseded_by: input.superseded_by,
                provenance: input.provenance,
                revision: current.revision + 1,
                updated_at: memory.now().millis(),
                ..current
            };
            sql::update(conn, &next)?;
            Ok(next)
        })
        .await
    }

    /// Brings back an earlier revision as a person's write. The content passes the checks of a new
    /// write; the anchors keep the hashes of that revision.
    pub async fn restore(&self, input: RestoreInput) -> Result<Entry, Failure> {
        require(&[&input.workspace_id, &input.id], "workspace_id and id are required")?;
        if input.expected_revision == 0 || input.restore_revision == 0 {
            return Err(invalid("expected_revision and restore_revision must be >= 1"));
        }
        let gate = Gate {
            workspace_id: input.workspace_id.clone(),
            entry_id: input.id.clone(),
            session_id: input.provenance.session_id.clone(),
            label: None,
        };
        self.write(Operation::Restore, gate, move |memory, conn| {
            let current = load_at(conn, &input.workspace_id, &input.id, input.expected_revision)?;
            let snapshot = snapshot(conn, &input.workspace_id, &input.id, input.restore_revision)?;
            let candidate = Candidate {
                kind: Some(snapshot.kind),
                label: &snapshot.label,
                summary: &snapshot.summary,
                body: &snapshot.body,
                keywords: &snapshot.keywords,
                anchors: anchor_names(&snapshot.anchors),
                content: true,
                ..Candidate::default()
            };
            check(&*memory.parts.scanner, &candidate)?;
            let gate = Gate {
                workspace_id: input.workspace_id.clone(),
                entry_id: input.id.clone(),
                session_id: input.provenance.session_id.clone(),
                label: Some(snapshot.label.clone()),
            };
            memory.database_checks(conn, &gate)?;
            sql::unindex(conn, &input.workspace_id, &input.id)?;
            let next = EntryRow {
                author: Author::User,
                verified: true,
                validity: Validity::Valid,
                invalid_reason: String::new(),
                superseded_by: String::new(),
                provenance: input.provenance,
                revision: current.revision + 1,
                updated_at: memory.now().millis(),
                id: current.id,
                workspace_id: current.workspace_id,
                ..snapshot
            };
            sql::update(conn, &next)?;
            sql::index(conn, &next.id)?;
            Ok(next)
        })
        .await
    }

    /// Marks an entry verified by a person.
    pub async fn verify(&self, input: VerifyInput) -> Result<Entry, Failure> {
        require(&[&input.workspace_id, &input.id], "workspace_id and id are required")?;
        require_revision(input.expected_revision)?;
        let gate = Gate {
            workspace_id: input.workspace_id.clone(),
            entry_id: input.id.clone(),
            session_id: input.provenance.session_id.clone(),
            label: None,
        };
        self.write(Operation::Verify, gate, move |memory, conn| {
            let current = load_at(conn, &input.workspace_id, &input.id, input.expected_revision)?;
            let next = EntryRow {
                author: Author::User,
                verified: true,
                provenance: input.provenance,
                revision: current.revision + 1,
                updated_at: memory.now().millis(),
                ..current
            };
            sql::update(conn, &next)?;
            Ok(next)
        })
        .await
    }

    /// The transaction of one write. The event is sent on the database thread, so a caller that
    /// stops waiting loses neither the write nor its news.
    async fn write(
        &self,
        op: Operation,
        gate: Gate,
        mutate: impl FnOnce(&Memory, &Connection) -> Result<EntryRow, Failure> + Send + 'static,
    ) -> Result<Entry, Failure> {
        let row = self
            .db(move |memory, conn| {
                let tx = conn.transaction()?;
                memory.database_checks(&tx, &gate)?;
                let row = mutate(memory, &tx)?;
                sql::record(&tx, op, &row, &gate.session_id)?;
                memory.commit(tx)?;
                memory.announce(conn, op, &row);
                Ok(row)
            })
            .await?;
        let mut files = self.open_if(!row.anchors.is_empty(), &row.workspace_id).await;
        blocking(move || files.entry(row)).await
    }

    pub(crate) fn announce(&self, conn: &Connection, op: Operation, row: &EntryRow) {
        self.parts.events.written(&WrittenEvent {
            entry_id: row.id.clone(),
            workspace_id: row.workspace_id.clone(),
            revision: row.revision,
            author: row.author,
            op,
            // The write is committed: a failed count leaves the number out, not the event.
            unverified_count: count_unverified(conn, &row.workspace_id).ok(),
        });
    }

    /// The label is free, the session has writes left, the workspace has room.
    pub(crate) fn database_checks(&self, conn: &Connection, gate: &Gate) -> Result<(), Failure> {
        if let Some(label) = &gate.label {
            ensure_label_free(conn, &gate.workspace_id, label, &gate.entry_id)?;
        }
        if !gate.session_id.is_empty() {
            let hour_ago = self.now().millis() - Duration::from_secs(3_600).as_millis() as i64;
            let writes: i64 = conn.query_row(
                "SELECT COUNT(*) FROM workspace_memory_history WHERE session_id = ?1 AND written_at >= ?2",
                params![gate.session_id, hour_ago],
                |row| row.get(0),
            )?;
            let refused = self.refused.since(&gate.session_id, hour_ago);
            if writes.unsigned_abs().saturating_add(refused) >= self.parts.limits.writes_per_session_hour {
                return Err(rate_limited());
            }
        }
        if gate.label.is_some() {
            self.ensure_room(conn, &gate.workspace_id, &gate.entry_id)?;
        }
        Ok(())
    }

    /// Room for one more valid entry, unless `entry_id` is already one.
    pub(crate) fn ensure_room(&self, conn: &Connection, workspace_id: &str, entry_id: &str) -> Result<(), Failure> {
        if sql::find(conn, workspace_id, entry_id)?.is_some_and(|row| row.validity == Validity::Valid) {
            return Ok(());
        }
        let valid: i64 = conn.query_row(
            "SELECT COUNT(*) FROM workspace_memory_entries WHERE workspace_id = ?1 AND validity = 'valid'",
            [workspace_id],
            |row| row.get(0),
        )?;
        if valid.unsigned_abs() >= self.parts.limits.valid_entries_per_workspace {
            return Err(limit_reached());
        }
        Ok(())
    }

    /// Hashes the files a write anchors to, reading each once.
    async fn hash_anchors(&self, workspace_id: &str, inputs: &[AnchorInput]) -> Result<Vec<Anchor>, Failure> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let inputs = inputs.to_vec();
        let mut files = self.open(workspace_id).await;
        blocking(move || {
            inputs
                .into_iter()
                .map(|input| {
                    require(&[&input.root_name, &input.rel_path], "anchor root_name and rel_path are required")?;
                    let content_hash =
                        files.hash(&input.root_name, &input.rel_path).map_err(|code| coded(code, "hash workspace anchor"))?;
                    Ok(Anchor { root_name: input.root_name, rel_path: input.rel_path, content_hash })
                })
                .collect()
        })
        .await?
    }
}

impl Gate {
    pub(crate) fn content(input: &AddInput, entry_id: &str) -> Self {
        Self {
            workspace_id: input.workspace_id.clone(),
            entry_id: entry_id.to_owned(),
            session_id: input.provenance.session_id.clone(),
            label: Some(input.label.clone()),
        }
    }
}

pub(crate) fn content_candidate(input: &AddInput) -> Candidate<'_> {
    Candidate {
        kind: input.kind,
        label: &input.label,
        summary: &input.summary,
        body: &input.body,
        keywords: &input.keywords,
        anchors: input.anchors.iter().map(|a| (a.root_name.as_str(), a.rel_path.as_str())).collect(),
        content: true,
        ..Candidate::default()
    }
}

pub(crate) fn anchor_names(anchors: &[Anchor]) -> Vec<(&str, &str)> {
    anchors.iter().map(|a| (a.root_name.as_str(), a.rel_path.as_str())).collect()
}

pub(crate) fn require_revision(expected: u64) -> Result<(), Failure> {
    if expected == 0 {
        return Err(invalid("expected_revision must be >= 1"));
    }
    Ok(())
}

/// The entry, at the revision the writer read.
pub(crate) fn load_at(conn: &Connection, workspace_id: &str, id: &str, expected: u64) -> Result<EntryRow, Failure> {
    let current = sql::load(conn, workspace_id, id)?;
    if current.revision != expected {
        return Err(conflict(current.revision));
    }
    Ok(current)
}

pub(crate) fn ensure_label_free(conn: &Connection, workspace_id: &str, label: &str, own_id: &str) -> Result<(), Failure> {
    let holder: Option<String> = conn
        .query_row(
            "SELECT id FROM workspace_memory_entries WHERE workspace_id = ?1 AND label = ?2 AND validity = 'valid' LIMIT 1",
            [workspace_id, label],
            |row| row.get(0),
        )
        .optional()?;
    match holder {
        Some(id) if id != own_id => Err(label_taken()),
        _ => Ok(()),
    }
}

pub(crate) fn count_unverified(conn: &Connection, workspace_id: &str) -> Result<u64, Failure> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_memory_entries WHERE workspace_id = ?1 AND validity = 'valid' AND verified = 0",
        [workspace_id],
        |row| row.get(0),
    )?;
    u64::try_from(count).map_err(|_| internal("count unverified workspace memory entries"))
}

/// The content of one history row, as an entry row of that time.
fn snapshot(conn: &Connection, workspace_id: &str, entry_id: &str, revision: u64) -> Result<EntryRow, Failure> {
    let missing = || coded(Code::NotFound, "workspace memory history revision not found");
    let revision = i64::try_from(revision).map_err(|_| missing())?;
    let sql = "SELECT entry_id, workspace_id, kind, label, summary, body, keywords_json, anchors_json, author, verified, \
               validity, invalid_reason, superseded_by, provenance_json, revision, written_at FROM workspace_memory_history \
               WHERE workspace_id = ?1 AND entry_id = ?2 AND revision = ?3";
    let found = conn.query_row(sql, params![workspace_id, entry_id, revision], EntryRow::read).optional()?;
    found.ok_or_else(missing)
}
