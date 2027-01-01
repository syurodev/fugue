//! Real PostgreSQL 17 integration tests for `TableDdl`, `CompletionSnapshot`, result column
//! sources (including partition and inheritance ancestors and `FetchPage`), and DDL cache drop
//! across transactions.

use fugue_platform::errcode::Code;

use super::{draft, Fixture};
use crate::catalog::ddl::WARN_DDL_UNSUPPORTED;
use crate::catalog::model::WARN_NOT_VISIBLE;
use crate::{Auth, RunInput, SslChoice, SslMode};

fn pg_draft(name: &str, port: u16, filter: Vec<String>) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "postgres".to_owned();
    d.settings.database = "postgres".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.settings.schema_filter = filter;
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn run_in(sid: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: sid.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

async fn exec_ok(f: &Fixture, sid: &str, sql: &str) {
    let out = f.db.run_query(run_in(sid, sql, 0)).await.unwrap();
    for r in &out.results {
        assert!(r.error.is_none(), "sql failed: {sql}: {:?}", r.error);
    }
}

async fn test_table_ddl_recreate(f: &Fixture, conn_id: &str, sid: &str) {
    let hostile_tbl = "h\"t;x\n\u{202E}1";
    let hostile_col = "c\"x;\u{202E}y";
    exec_ok(
        f,
        sid,
        "DROP SCHEMA IF EXISTS fugue_ddl_b CASCADE; DROP SCHEMA IF EXISTS fugue_ddl_a CASCADE; \
         CREATE SCHEMA fugue_ddl_a; CREATE SCHEMA fugue_ddl_b; \
         CREATE TABLE fugue_ddl_a.parent (id int PRIMARY KEY, code text UNIQUE DEFERRABLE INITIALLY DEFERRED); \
         CREATE TABLE fugue_ddl_a.child ( \
           id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
           pid int NOT NULL, \
           code text NOT NULL, \
           label text, \
           full_label text GENERATED ALWAYS AS (code || ':' || coalesce(label, '')) STORED, \
           CONSTRAINT child_pid_fk FOREIGN KEY (pid) REFERENCES fugue_ddl_a.parent(id) MATCH SIMPLE ON DELETE CASCADE NOT VALID, \
           CONSTRAINT child_pid_chk CHECK (pid > 0) \
         ); \
         CREATE INDEX child_lower_idx ON fugue_ddl_a.child (lower(label)); \
         CREATE VIEW fugue_ddl_a.v_child AS SELECT id, pid, code FROM fugue_ddl_a.child; \
         CREATE MATERIALIZED VIEW fugue_ddl_a.mv_child AS SELECT id, pid FROM fugue_ddl_a.child; \
         CREATE TABLE fugue_ddl_a.part_t (id int PRIMARY KEY) PARTITION BY RANGE (id); \
         CREATE TABLE fugue_ddl_a.part_t_1 PARTITION OF fugue_ddl_a.part_t FOR VALUES FROM (0) TO (100);",
    )
    .await;
    let create_hostile = format!(
        "CREATE TABLE fugue_ddl_a.\"{}\" (\"{}\" text NOT NULL PRIMARY KEY)",
        hostile_tbl.replace('"', "\"\""),
        hostile_col.replace('"', "\"\"")
    );
    exec_ok(f, sid, &create_hostile).await;

    // Partitioned table returns empty DDL with ddl_unsupported.
    let part_ddl = f.db.table_ddl(conn_id, "", "", "fugue_ddl_a", "part_t").await.unwrap();
    assert!(part_ddl.text.is_empty());
    assert!(part_ddl.warnings.iter().any(|w| w.code == WARN_DDL_UNSUPPORTED));

    // Hostile table DDL keeps exact bytes and sets has_hidden_characters.
    let hostile_ddl = f.db.table_ddl(conn_id, "", "", "fugue_ddl_a", hostile_tbl).await.unwrap();
    assert!(hostile_ddl.warnings.is_empty(), "{:?}", hostile_ddl.warnings);
    assert!(hostile_ddl.has_hidden_characters);
    assert!(hostile_ddl.text.contains("\u{202E}"));

    // Recreate parent, child, view, materialized view, and hostile table in empty schema fugue_ddl_b.
    for obj in ["parent", "child", "v_child", "mv_child", hostile_tbl] {
        let ddl = f.db.table_ddl(conn_id, "", "", "fugue_ddl_a", obj).await.unwrap();
        assert!(ddl.warnings.is_empty(), "{obj}: {:?}", ddl.warnings);
        assert!(!ddl.text.is_empty(), "{obj} DDL empty");
        let relocated = ddl.text.replace("fugue_ddl_a", "fugue_ddl_b");
        exec_ok(f, sid, &relocated).await;
    }
    let recreated_child = f.db.describe_table(conn_id, "", "", "fugue_ddl_b", "child").await.unwrap();
    assert_eq!(recreated_child.columns.len(), 5);
    assert_eq!(recreated_child.foreign_keys.len(), 1);
    assert_eq!(recreated_child.indexes.len(), 2);
}

async fn test_completion_and_sources(f: &Fixture, conn_id: &str, sid: &str) {
    // CompletionSnapshot reads uncached + cached + hidden schema.
    let snap = f.db.completion_snapshot(conn_id, "", "", &["fugue_ddl_a".to_owned(), "hidden_s".to_owned()]).await.unwrap();
    assert!(!snap.truncated);
    assert!(snap.warnings.iter().any(|w| w.code == WARN_NOT_VISIBLE && w.schema == "hidden_s"));
    assert!(snap.schemas[0].tables.iter().any(|t| t.name.name == "child" && t.columns.len() == 5));
    // Cached hit returns identical snapshot.
    let cached = f.db.completion_snapshot(conn_id, "", "", &["fugue_ddl_a".to_owned()]).await.unwrap();
    assert_eq!(cached.schemas[0].tables.len(), snap.schemas[0].tables.len());

    // Inheritance + partition source ancestors + FetchPage preservation.
    exec_ok(
        f,
        sid,
        "DROP SCHEMA IF EXISTS fugue_src CASCADE; CREATE SCHEMA fugue_src; \
         CREATE TABLE fugue_src.base (id int PRIMARY KEY, note text NOT NULL); \
         CREATE TABLE fugue_src.sub (extra text) INHERITS (fugue_src.base); \
         INSERT INTO fugue_src.sub VALUES (1, 'a', 'x'), (2, 'b', 'y'); \
         INSERT INTO fugue_ddl_a.part_t VALUES (1), (2);",
    )
    .await;

    let inh = f.db.run_query(run_in(sid, "SELECT id, note, extra, 42 AS expr FROM fugue_src.sub ORDER BY id", 1)).await.unwrap();
    let cols = &inh.results[0].columns;
    assert_eq!((cols[0].source_schema.as_str(), cols[0].source_table.as_str(), cols[0].source_column.as_str()), ("fugue_src", "sub", "id"));
    assert_eq!(cols[0].source_relkind, "r");
    assert!(cols[0].source_ancestors.iter().any(|a| a.schema == "fugue_src" && a.table == "base"));
    assert_eq!(cols[1].nullable, Some(false));
    assert!(!cols[3].source_lookup_failed && cols[3].source_table.is_empty());

    // FetchPage keeps resolved column sources.
    let p2 = f.db.fetch_page(sid, "", &inh.query_id, 1).await.unwrap();
    assert_eq!(p2.columns[0].source_table, "sub");
    assert!(p2.columns[0].source_ancestors.iter().any(|a| a.table == "base"));

    // Partition leaf source ancestors include partitioned parent.
    let part = f.db.run_query(run_in(sid, "SELECT id FROM fugue_ddl_a.part_t_1 ORDER BY id", 1)).await.unwrap();
    assert_eq!(part.results[0].columns[0].source_table, "part_t_1");
    assert!(part.results[0].columns[0].source_ancestors.iter().any(|a| a.schema == "fugue_ddl_a" && a.table == "part_t"));
}

async fn test_ddl_tx_cache_drop(f: &Fixture, conn_id: &str, sid: &str) {
    // Prime cache with fugue_ddl_a objects (table `tx_added` does not exist yet).
    let before = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(!before.objects.iter().any(|o| o.name.name == "tx_added"));

    // DDL inside a transaction: before commit, another read caches the pre-DDL state.
    exec_ok(f, sid, "BEGIN; CREATE TABLE fugue_ddl_a.tx_added (id int);").await;
    let during = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(!during.objects.iter().any(|o| o.name.name == "tx_added"));

    // Commit drops cache again so the next read sees `tx_added`.
    let _ = f.db.commit(sid, "").await.unwrap();
    let after = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(after.objects.iter().any(|o| o.name.name == "tx_added"), "cache must drop on Commit after DDL");

    // Typed COMMIT also drops cache again.
    exec_ok(f, sid, "BEGIN; CREATE TABLE fugue_ddl_a.tx_added2 (id int);").await;
    let _ = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    exec_ok(f, sid, "COMMIT").await;
    let after2 = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(after2.objects.iter().any(|o| o.name.name == "tx_added2"), "cache must drop on typed COMMIT after DDL");
}

#[tokio::test]
#[ignore = "requires Docker PG17: FUGUE_TEST_PG_PORT=15435 FUGUE_TEST_PG_PASSWORD=testpw cargo test --locked -p fugue-database pg_docker_ddl -- --ignored"]
async fn pg_docker_ddl_suite() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15435);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let saved = f.save(pg_draft("ddl-pg17", port, vec!["fugue_ddl_*".to_owned(), "fugue_src".to_owned()]), &pw).await.unwrap();
    let s = f.db.open_session(&saved.id, "", "").await.unwrap();

    test_table_ddl_recreate(&f, &saved.id, &s.session_id).await;
    test_completion_and_sources(&f, &saved.id, &s.session_id).await;
    test_ddl_tx_cache_drop(&f, &saved.id, &s.session_id).await;
    super::pg_docker_ddl_extra::test_ddl_fidelity_and_catalog_compare(&f, &saved.id, &s.session_id).await;
    super::pg_docker_ddl_extra::test_sources_wide_and_uncommitted(&f, &saved.id, &s.session_id).await;
    super::pg_docker_ddl_extra::test_cancel_during_blocked_source_lookup(&f, &saved.id, &s.session_id).await;

    // Missing table returns NotFound.
    assert_eq!(f.db.table_ddl(&saved.id, "", "", "fugue_ddl_a", "nope").await.unwrap_err().code(), Code::NotFound);

    exec_ok(
        &f,
        &s.session_id,
        "DROP SCHEMA IF EXISTS fugue_src CASCADE; DROP SCHEMA IF EXISTS fugue_ddl_b CASCADE; DROP SCHEMA IF EXISTS fugue_ddl_a CASCADE",
    )
    .await;
    f.db.close_session(&s.session_id, "").await.unwrap();
    f.db.close().await;
}
