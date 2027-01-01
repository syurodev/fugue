//! Extended real PostgreSQL 17 tests for FUG-672 review fixes:
//! - Late column selection from a >10-column table resolves source metadata.
//! - Uncommitted table created inside an open transaction sets `source_lookup_failed = true`.
//! - `TableDdl` recreates views with options/`WITH CHECK OPTION`, `UNLOGGED` tables with RLS,
//!   column `COLLATE`, identity sequence options, and owned/serial sequences, verified by
//!   comparing catalog state between schemas.
//! - Partitions and inherited tables return `ddl_unsupported`.
//! - `COMMIT AND CHAIN` after DDL in a transaction drops the catalog cache.

use super::Fixture;
use crate::catalog::ddl::WARN_DDL_UNSUPPORTED;
use crate::RunInput;

fn run_in(sid: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: sid.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

async fn exec_ok(f: &Fixture, sid: &str, sql: &str) {
    let out = f.db.run_query(run_in(sid, sql, 0)).await.unwrap();
    for r in &out.results {
        assert!(r.error.is_none(), "sql failed: {sql}: {:?}", r.error);
    }
}

async fn query_row_text(f: &Fixture, sid: &str, sql: &str) -> Vec<String> {
    let out = f.db.run_query(run_in(sid, sql, 10)).await.unwrap();
    let r = &out.results[0];
    assert!(r.error.is_none(), "sql failed: {sql}: {:?}", r.error);
    assert_eq!(r.rows.len(), 1, "expected 1 row for {sql}");
    r.rows[0].iter().map(|c| c.text.clone()).collect()
}

pub(super) async fn test_ddl_fidelity_and_catalog_compare(f: &Fixture, conn_id: &str, sid: &str) {
    exec_ok(
        f,
        sid,
        "CREATE TABLE fugue_ddl_a.base_v (id int PRIMARY KEY, active boolean NOT NULL); \
         CREATE VIEW fugue_ddl_a.v_sec WITH (security_invoker = true, security_barrier = true) AS \
           SELECT id, active FROM fugue_ddl_a.base_v WHERE active WITH LOCAL CHECK OPTION; \
         CREATE UNLOGGED TABLE fugue_ddl_a.fid_t ( \
           ser_id serial NOT NULL, \
           id_col bigint GENERATED ALWAYS AS IDENTITY (START WITH 10 INCREMENT BY 5 MINVALUE 1 MAXVALUE 1000 CACHE 2 CYCLE) NOT NULL, \
           tag text COLLATE \"C\" NOT NULL, \
           CONSTRAINT fid_t_pk PRIMARY KEY (ser_id) \
         ); \
         ALTER TABLE fugue_ddl_a.fid_t ENABLE ROW LEVEL SECURITY; \
         ALTER TABLE fugue_ddl_a.fid_t FORCE ROW LEVEL SECURITY;",
    )
    .await;

    // Partition leaf and inherited table return ddl_unsupported with empty DDL.
    for (sch, tbl) in [("fugue_ddl_a", "part_t_1"), ("fugue_src", "sub")] {
        let d = f.db.table_ddl(conn_id, "", "", sch, tbl).await.unwrap();
        assert!(d.text.is_empty(), "{sch}.{tbl} must withhold DDL");
        assert!(d.warnings.iter().any(|w| w.code == WARN_DDL_UNSUPPORTED), "{sch}.{tbl}: {:?}", d.warnings);
    }

    // Recreate base_v, v_sec, and fid_t in fugue_ddl_b.
    for obj in ["base_v", "v_sec", "fid_t"] {
        let ddl = f.db.table_ddl(conn_id, "", "", "fugue_ddl_a", obj).await.unwrap();
        assert!(ddl.warnings.is_empty(), "{obj}: {:?}", ddl.warnings);
        let relocated = ddl.text.replace("fugue_ddl_a", "fugue_ddl_b");
        exec_ok(f, sid, &relocated).await;
    }

    // Compare view reloptions (security_invoker, security_barrier, check_option=local).
    let opts_sql = |sch: &str| {
        format!(
            "SELECT pg_catalog.array_to_string(ARRAY(SELECT x FROM pg_catalog.unnest(c.reloptions) x ORDER BY x), ',') \
             FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = '{sch}' AND c.relname = 'v_sec'"
        )
    };
    let opts_a = query_row_text(f, sid, &opts_sql("fugue_ddl_a")).await;
    let opts_b = query_row_text(f, sid, &opts_sql("fugue_ddl_b")).await;
    assert_eq!(opts_a, opts_b, "view reloptions must match");
    assert!(opts_a[0].contains("security_invoker=true"));
    assert!(opts_a[0].contains("security_barrier=true"));
    assert!(opts_a[0].contains("check_option=local"));

    // Compare persistence, RLS flags, column collation, identity sequence params, and owned sequence dependency.
    let tbl_sql = |sch: &str| {
        format!(
            "SELECT c.relpersistence::text, c.relrowsecurity::text, c.relforcerowsecurity::text, \
             (SELECT col.collname::text FROM pg_catalog.pg_attribute a \
               JOIN pg_catalog.pg_collation col ON col.oid = a.attcollation \
               WHERE a.attrelid = c.oid AND a.attname = 'tag'), \
             (SELECT s.seqstart::text || ',' || s.seqincrement::text || ',' || s.seqmin::text || ',' || \
               s.seqmax::text || ',' || s.seqcache::text || ',' || s.seqcycle::text \
               FROM pg_catalog.pg_attribute a \
               JOIN pg_catalog.pg_depend dep ON dep.refobjid = c.oid AND dep.refobjsubid = a.attnum AND dep.deptype = 'i' \
               JOIN pg_catalog.pg_sequence s ON s.seqrelid = dep.objid \
               WHERE a.attrelid = c.oid AND a.attname = 'id_col'), \
             (SELECT count(*)::text FROM pg_catalog.pg_depend dep \
               JOIN pg_catalog.pg_class sc ON sc.oid = dep.objid AND sc.relkind = 'S' \
               WHERE dep.refobjid = c.oid AND dep.deptype = 'a') \
             FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = '{sch}' AND c.relname = 'fid_t'"
        )
    };
    let cat_a = query_row_text(f, sid, &tbl_sql("fugue_ddl_a")).await;
    let cat_b = query_row_text(f, sid, &tbl_sql("fugue_ddl_b")).await;
    assert_eq!(cat_a, cat_b, "table catalog state must match after recreating DDL");
    assert_eq!(cat_a[0], "u");
    assert_eq!(cat_a[1], "true");
    assert_eq!(cat_a[2], "true");
    assert_eq!(cat_a[3], "C");
    assert_eq!(cat_a[4], "10,5,1,1000,2,true");
    assert_eq!(cat_a[5], "1");
}

pub(super) async fn test_sources_wide_and_uncommitted(f: &Fixture, conn_id: &str, sid: &str) {
    // Table with 12 columns: select only column 12 alone.
    exec_ok(
        f,
        sid,
        "CREATE TABLE fugue_ddl_a.wide_t (c1 int, c2 int, c3 int, c4 int, c5 int, c6 int, \
         c7 int, c8 int, c9 int, c10 int, c11 int, secret_last text NOT NULL); \
         INSERT INTO fugue_ddl_a.wide_t (secret_last) VALUES ('val');",
    )
    .await;
    let wide = f.db.run_query(run_in(sid, "SELECT secret_last FROM fugue_ddl_a.wide_t", 1)).await.unwrap();
    let c = &wide.results[0].columns[0];
    assert!(!c.source_lookup_failed, "late column source lookup must succeed");
    assert_eq!((c.source_schema.as_str(), c.source_table.as_str(), c.source_column.as_str()), ("fugue_ddl_a", "wide_t", "secret_last"));
    assert_eq!(c.nullable, Some(false));

    // Table created in the session's uncommitted transaction is invisible to the pooled lookup.
    exec_ok(f, sid, "BEGIN; CREATE TABLE fugue_ddl_a.uncomm_t (a int NOT NULL); INSERT INTO fugue_ddl_a.uncomm_t VALUES (1);").await;
    let uncomm = f.db.run_query(run_in(sid, "SELECT a FROM fugue_ddl_a.uncomm_t", 1)).await.unwrap();
    let uc = &uncomm.results[0].columns[0];
    assert!(uc.source_lookup_failed, "unresolved sourced column from uncommitted table must set source_lookup_failed");
    assert!(uc.source_table.is_empty());
    let _ = f.db.rollback(sid, "").await.unwrap();

    // COMMIT AND CHAIN after DDL inside a transaction drops the cache while staying in a transaction.
    let _ = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    exec_ok(f, sid, "BEGIN; CREATE TABLE fugue_ddl_a.tx_chain (id int);").await;
    let during = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(!during.objects.iter().any(|o| o.name.name == "tx_chain"));
    exec_ok(f, sid, "COMMIT AND CHAIN").await;
    let after = f.db.list_objects(conn_id, "", "", "fugue_ddl_a").await.unwrap();
    assert!(after.objects.iter().any(|o| o.name.name == "tx_chain"), "COMMIT AND CHAIN must drop cache");
    let _ = f.db.rollback(sid, "").await.unwrap();
}

async fn wait_for_blocked_inherits_lock(f: &Fixture, obs_sid: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let rows = query_row_text(
            f,
            obs_sid,
            "SELECT count(*)::text FROM pg_catalog.pg_locks \
             WHERE relation = 'pg_catalog.pg_inherits'::regclass AND NOT granted",
        )
        .await;
        if rows[0] != "0" {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "timed out waiting for pooled lookup to block on pg_inherits");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

pub(super) async fn test_cancel_during_blocked_source_lookup(f: &Fixture, conn_id: &str, sid: &str) {
    exec_ok(
        f,
        sid,
        "CREATE TABLE fugue_ddl_a.upd_t (id int PRIMARY KEY, v int NOT NULL); \
         INSERT INTO fugue_ddl_a.upd_t VALUES (1, 0);",
    )
    .await;
    let s_lock = f.db.open_session(conn_id, "", "").await.unwrap();
    let s_obs = f.db.open_session(conn_id, "", "").await.unwrap();

    // Case 1: autocommit UPDATE ... RETURNING finishes on server while source lookup is blocked.
    exec_ok(f, &s_lock.session_id, "BEGIN; LOCK TABLE pg_catalog.pg_inherits IN ACCESS EXCLUSIVE MODE;").await;
    let db1 = std::sync::Arc::clone(&f.db);
    let sid1 = sid.to_owned();
    let t1 =
        tokio::spawn(async move { db1.run_query(run_in(&sid1, "UPDATE fugue_ddl_a.upd_t SET v = 1 WHERE id = 1 RETURNING v", 10)).await });
    wait_for_blocked_inherits_lock(f, &s_obs.session_id).await;
    assert!(f.db.cancel_query(sid, "").await.unwrap());
    let out1 = tokio::time::timeout(std::time::Duration::from_secs(3), t1).await.unwrap().unwrap().unwrap();
    let _ = f.db.rollback(&s_lock.session_id, "").await.unwrap();
    let stored1 = query_row_text(f, &s_obs.session_id, "SELECT v::text FROM fugue_ddl_a.upd_t WHERE id = 1").await;
    assert_eq!(stored1[0], "1");
    let r1 = &out1.results[0];
    assert!(r1.error.is_none(), "committed autocommit UPDATE must not report canceled: {:?}", r1.error);
    assert_eq!(r1.rows_affected, 1);
    assert_eq!(r1.rows[0][0].int_value, stored1[0].parse::<i64>().unwrap());
    assert!(r1.columns[0].source_lookup_failed);

    // Case 2: UPDATE ... RETURNING inside a transaction that is then committed.
    exec_ok(f, sid, "BEGIN;").await;
    exec_ok(f, &s_lock.session_id, "BEGIN; LOCK TABLE pg_catalog.pg_inherits IN ACCESS EXCLUSIVE MODE;").await;
    let db2 = std::sync::Arc::clone(&f.db);
    let sid2 = sid.to_owned();
    let t2 =
        tokio::spawn(async move { db2.run_query(run_in(&sid2, "UPDATE fugue_ddl_a.upd_t SET v = 2 WHERE id = 1 RETURNING v", 10)).await });
    wait_for_blocked_inherits_lock(f, &s_obs.session_id).await;
    assert!(f.db.cancel_query(sid, "").await.unwrap());
    let out2 = tokio::time::timeout(std::time::Duration::from_secs(3), t2).await.unwrap().unwrap().unwrap();
    let _ = f.db.rollback(&s_lock.session_id, "").await.unwrap();
    let _ = f.db.commit(sid, "").await.unwrap();
    let stored2 = query_row_text(f, &s_obs.session_id, "SELECT v::text FROM fugue_ddl_a.upd_t WHERE id = 1").await;
    assert_eq!(stored2[0], "2");
    let r2 = &out2.results[0];
    assert!(r2.error.is_none(), "in-tx UPDATE must not report canceled: {:?}", r2.error);
    assert_eq!(r2.rows_affected, 1);
    assert_eq!(r2.rows[0][0].int_value, stored2[0].parse::<i64>().unwrap());
    assert!(r2.columns[0].source_lookup_failed);

    f.db.close_session(&s_lock.session_id, "").await.unwrap();
    f.db.close_session(&s_obs.session_id, "").await.unwrap();
}
