//! The script the Go store ran, run here: the same refusals, the same stored bytes and index
//! rows, the same search results in the same order, the same overview, export and import.

use std::sync::Arc;

use std::time::Duration;

use serde::Deserialize;

use super::Harness;
use crate::overview::pack;
use crate::read::{rows, ListFilter};
use crate::{
    AddInput, AnchorInput, ApplyInput, Author, Choice, Entry, Failure, ImportChoice, InvalidateInput, Kind, Limits, Provenance,
    RestoreInput, Scanner, SearchInput, UpdateInput, Validity, VerifyInput,
};

#[derive(Deserialize, Clone)]
struct Op {
    op: String,
    workspace: String,
    id: String,
    revision: u64,
    restore: u64,
    kind: String,
    label: String,
    summary: String,
    body: String,
    keywords: Option<Vec<String>>,
    anchors: Option<Vec<AnchorInput>>,
    reason: String,
    superseded_by: String,
    author: String,
    provenance: Provenance,
    error: String,
}

#[derive(Deserialize)]
struct Hit {
    id: String,
    snippet: String,
    freshness: String,
    score: f64,
}

#[derive(Deserialize)]
struct Query {
    workspace: String,
    query: String,
    kind: String,
    include_invalid: bool,
    limit: usize,
    verified: Option<bool>,
    author: String,
    validity: String,
    approximate: bool,
    hits: Option<Vec<Hit>>,
}

#[derive(Deserialize)]
struct Pack {
    budget: usize,
    blocks: Option<Vec<String>>,
    lines: Option<Vec<String>>,
    omitted: usize,
}

#[derive(Deserialize)]
struct Item {
    item_id: String,
    entry_id: String,
    label: String,
    class: String,
    choice: String,
    reason: String,
    local_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Picked {
    #[serde(rename = "ItemID")]
    item_id: String,
    choice: String,
    new_label: String,
}

#[derive(Deserialize)]
struct Script {
    files: std::collections::HashMap<String, String>,
    changed: std::collections::HashMap<String, String>,
    ops: Vec<Op>,
    queries: Vec<Query>,
    packs: Vec<Pack>,
    export: String,
    import: String,
    items: Vec<Item>,
    choices: Vec<Picked>,
    added: u64,
    updated: u64,
    skipped: u64,
    entries: Vec<String>,
    history: Vec<String>,
    indexed: Vec<String>,
    counts: std::collections::BTreeMap<String, u64>,
}

fn content(op: &Op) -> AddInput {
    AddInput {
        workspace_id: op.workspace.clone(),
        kind: Kind::parse(&op.kind),
        label: op.label.clone(),
        summary: op.summary.clone(),
        body: op.body.clone(),
        keywords: op.keywords.clone().unwrap_or_default(),
        anchors: op.anchors.clone().unwrap_or_default(),
        author: Author::parse(&op.author).unwrap_or(Author::User),
        provenance: op.provenance.clone(),
    }
}

async fn run(h: &Harness, op: Op) -> Result<Entry, Failure> {
    h.clock.advance(Duration::from_millis(1_001));
    let content = content(&op);
    match op.op.as_str() {
        "add" => h.memory.add(content).await,
        "update" => h.memory.update(UpdateInput { id: op.id, expected_revision: op.revision, content }).await,
        "invalidate" => {
            let input = InvalidateInput {
                workspace_id: op.workspace,
                id: op.id,
                expected_revision: op.revision,
                reason: op.reason,
                superseded_by: op.superseded_by,
                author: content.author,
                provenance: op.provenance,
            };
            h.memory.invalidate(input).await
        }
        "restore" => {
            let input = RestoreInput {
                workspace_id: op.workspace,
                id: op.id,
                restore_revision: op.restore,
                expected_revision: op.revision,
                provenance: op.provenance,
            };
            h.memory.restore(input).await
        }
        _ => {
            let input = VerifyInput { workspace_id: op.workspace, id: op.id, expected_revision: op.revision, provenance: op.provenance };
            h.memory.verify(input).await
        }
    }
}

const ENTRIES: &str = "SELECT json_array(id, workspace_id, fts_rowid, kind, label, summary, body, keywords_json, anchors_json, author, \
verified, validity, invalid_reason, superseded_by, provenance_json, revision, updated_at) FROM workspace_memory_entries ORDER BY id";
const HISTORY: &str = "SELECT json_array(entry_id, workspace_id, revision, op, kind, label, summary, body, keywords_json, anchors_json, \
author, verified, validity, invalid_reason, superseded_by, provenance_json, session_id, written_at) FROM workspace_memory_history \
ORDER BY history_id";
const INDEXED: &str =
    "SELECT json_array('words', rowid) FROM workspace_memory_fts_words WHERE workspace_memory_fts_words MATCH '\"the\"*' \
UNION ALL SELECT json_array('trigram', rowid) FROM workspace_memory_fts_trigram WHERE workspace_memory_fts_trigram MATCH '\"the\"'";

/// Indexes the valid rows again, as was done before the Go searches were recorded: the SQLite of the Go
/// driver keeps deleted rows in the statistics bm25 reads, the one built here does not.
async fn rebuild_index(h: &Harness) {
    let rebuilt = h.store.call(|conn| {
        for table in ["workspace_memory_fts_words", "workspace_memory_fts_trigram"] {
            conn.execute_batch(&format!(
                "INSERT INTO {table}({table}) VALUES('delete-all'); INSERT INTO {table}(rowid, label, keywords_json, summary, body) \
                 SELECT fts_rowid, label, keywords_json, summary, body FROM workspace_memory_entries WHERE validity = 'valid' \
                 ORDER BY fts_rowid;"
            ))
            .map_err(|err| fugue_storage::db_error("rebuild index", err))?;
        }
        Ok(())
    });
    rebuilt.await.unwrap_or_else(|err| panic!("{err}"));
}

async fn searches(h: &Harness, queries: &[Query]) {
    for q in queries {
        let input = SearchInput {
            workspace_id: q.workspace.clone(),
            query: q.query.clone(),
            kind: Kind::parse(&q.kind),
            include_invalid: q.include_invalid,
            limit: q.limit,
            verified: q.verified,
            author: Author::parse(&q.author),
            validity: Validity::parse(&q.validity),
        };
        let asked = format!("{:?} kind={} validity={} author={} limit={}", q.query, q.kind, q.validity, q.author, q.limit);
        let found = h.memory.search(input).await.unwrap_or_else(|err| panic!("{asked}: {err}"));
        assert_eq!(found.approximate, q.approximate, "{asked}");
        let got: Vec<(&str, &str, &str)> =
            found.results.iter().map(|r| (r.id.as_str(), r.snippet.as_str(), r.freshness.as_str())).collect();
        let hits = q.hits.as_deref().unwrap_or_default();
        let want: Vec<(&str, &str, &str)> = hits.iter().map(|r| (r.id.as_str(), r.snippet.as_str(), r.freshness.as_str())).collect();
        assert_eq!(got, want, "{asked}");
        for (got, want) in found.results.iter().zip(hits) {
            assert!((got.score - want.score).abs() < 1e-9, "{asked}: {} scored {} for {}", got.id, got.score, want.score);
        }
    }
}

async fn packs(h: &Harness, packs: &[Pack]) {
    for want in packs {
        let budget = want.budget;
        let packed = h
            .memory
            .db(move |_, conn| {
                let filter = ListFilter { workspace_id: "ws-1".to_owned(), validity: Some(Validity::Valid), ..ListFilter::default() };
                Ok(pack(rows(conn, &filter)?, budget))
            })
            .await
            .unwrap_or_else(|err| panic!("pack: {err}"));
        let ids = |rows: &[crate::sql::EntryRow]| rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&packed.pinned), want.blocks.clone().unwrap_or_default(), "budget {budget}");
        assert_eq!(ids(&packed.others), want.lines.clone().unwrap_or_default(), "budget {budget}");
        assert_eq!(packed.omitted, want.omitted, "budget {budget}");
    }
}

async fn import(h: &Harness, script: &Script) {
    let preview = h.memory.preview("ws-1", script.import.clone().into_bytes()).await.unwrap_or_else(|err| panic!("preview: {err}"));
    assert_eq!(preview.items.len(), script.items.len());
    for (got, want) in preview.items.iter().zip(&script.items) {
        let got_row = (&got.item_id, &got.entry_id, &got.label, got.class.as_str(), got.default_choice.as_str(), &got.reject_reason);
        let want_row = (&want.item_id, &want.entry_id, &want.label, want.class.as_str(), want.choice.as_str(), &want.reason);
        assert_eq!(got_row, want_row);
        assert_eq!(got.local.as_ref().map_or("", |local| local.id.as_str()), want.local_id, "{}", want.item_id);
    }
    let choice = |word: &str| {
        [ImportChoice::KeepLocal, ImportChoice::TakeImported, ImportChoice::KeepBoth, ImportChoice::Skip, ImportChoice::Rename]
            .into_iter()
            .find(|choice| choice.as_str() == word)
    };
    let choices = script
        .choices
        .iter()
        .map(|p| Choice { item_id: p.item_id.clone(), choice: choice(&p.choice), new_label: p.new_label.clone() })
        .collect();
    h.clock.advance(Duration::from_secs(60));
    let input =
        ApplyInput { workspace_id: "ws-1".to_owned(), principal: "app".to_owned(), import_file: " notes <1>.md ".to_owned(), choices };
    let applied = h.memory.apply(Arc::new(preview), input).await.unwrap_or_else(|err| panic!("apply: {err}"));
    assert_eq!((applied.added, applied.updated, applied.skipped), (script.added, script.updated, script.skipped));
}

#[tokio::test]
async fn the_store_does_what_the_go_store_did() {
    let script: Script = serde_json::from_str(include_str!("../../testdata/store.json")).unwrap_or_else(|err| panic!("store.json: {err}"));
    let h = Harness::with(Limits { writes_per_session_hour: 1_000, ..Limits::default() }, std::sync::Arc::new(Scanner));
    for (path, text) in &script.files {
        h.file("main", path, text);
    }
    for (at, op) in script.ops.iter().enumerate() {
        let refused = run(&h, op.clone()).await.err().map(|failure| failure.error.message().to_owned()).unwrap_or_default();
        assert_eq!(refused, op.error, "op {at}: {} {}", op.op, op.label);
    }
    for (path, text) in &script.changed {
        h.file("main", path, text);
    }
    rebuild_index(&h).await;
    searches(&h, &script.queries).await;
    packs(&h, &script.packs).await;
    let exported = h.memory.export("ws-1").await.unwrap_or_else(|err| panic!("export: {err}"));
    assert_eq!(String::from_utf8_lossy(&exported), script.export);
    import(&h, &script).await;
    assert_eq!(h.column(ENTRIES).await, script.entries);
    assert_eq!(h.column(HISTORY).await, script.history);
    assert_eq!(h.column(INDEXED).await, script.indexed);
    assert_eq!(h.memory.unverified_counts().await.unwrap_or_default(), script.counts);
}
