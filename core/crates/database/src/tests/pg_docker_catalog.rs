//! Real PostgreSQL 17 catalog tests: executes every SQL constant in `catalog::pg_sql`,
//! checks golden parity, hardening invariants (DBA-15..17), overloaded routines, retry on
//! terminated pooled connection, and connections saved without a database name.

use std::time::{Duration, Instant};

use fugue_platform::errcode::Code;

use super::{draft, Fixture};
use crate::catalog::model::{is_catalog_unimplemented, WARN_PERMISSION_DENIED};
use crate::{Auth, RunInput, SslChoice, SslMode};

fn pg_draft(name: &str, port: u16, user: &str, database: &str) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = user.to_owned();
    d.settings.database = database.to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn run_in(sid: &str, sql: &str) -> RunInput {
    RunInput { session_id: sid.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows: 0, acknowledged_warning: false }
}

async fn exec_ok(f: &Fixture, sid: &str, sql: &str) {
    let out = f.db.run_query(run_in(sid, sql)).await.unwrap();
    for r in &out.results {
        assert!(r.error.is_none(), "sql failed: {sql}: {:?}", r.error);
    }
}

async fn scalar_int(f: &Fixture, sid: &str, sql: &str) -> i64 {
    let out = f.db.run_query(run_in(sid, sql)).await.unwrap();
    assert!(out.results[0].error.is_none(), "sql failed: {sql}: {:?}", out.results[0].error);
    out.results[0].rows[0][0].int_value
}

async fn test_golden_and_overloads(f: &Fixture, conn_id: &str, sid: &str, port: u16, pw: &str) {
    exec_ok(
        f,
        sid,
        "DROP SCHEMA IF EXISTS fugue_cat_locked CASCADE; DROP SCHEMA IF EXISTS fugue_cat_b CASCADE; DROP SCHEMA IF EXISTS fugue_cat_a CASCADE; \
         DROP ROLE IF EXISTS fugue_cat_reader; \
         CREATE SCHEMA fugue_cat_a; CREATE SCHEMA fugue_cat_b; CREATE SCHEMA fugue_cat_locked; \
         CREATE TABLE fugue_cat_a.parent (id int PRIMARY KEY, code text NOT NULL UNIQUE, note text DEFAULT 'x', amount numeric(10,2) CHECK (amount >= 0), full_name text GENERATED ALWAYS AS (code || '!') STORED); \
         COMMENT ON TABLE fugue_cat_a.parent IS 'the parents'; \
         COMMENT ON COLUMN fugue_cat_a.parent.code IS 'the code'; \
         CREATE TABLE fugue_cat_a.child (id serial PRIMARY KEY, parent_id int NOT NULL REFERENCES fugue_cat_a.parent (id) ON DELETE CASCADE, label text, tags text[]); \
         CREATE INDEX child_label_idx ON fugue_cat_a.child (lower(label)); \
         CREATE TABLE fugue_cat_a.nopk (x int, y text); \
         CREATE VIEW fugue_cat_a.v AS SELECT id, code FROM fugue_cat_a.parent; \
         CREATE MATERIALIZED VIEW fugue_cat_a.mv AS SELECT id FROM fugue_cat_a.parent; \
         CREATE SEQUENCE fugue_cat_a.seq; \
         CREATE FUNCTION fugue_cat_a.fn(i int) RETURNS int LANGUAGE sql AS 'SELECT i'; \
         CREATE FUNCTION fugue_cat_a.fn(i int, j int) RETURNS int LANGUAGE sql AS 'SELECT i + j'; \
         CREATE PROCEDURE fugue_cat_a.proc() LANGUAGE sql AS 'SELECT 1'; \
         CREATE TABLE fugue_cat_b.other (id int PRIMARY KEY, parent_id int REFERENCES fugue_cat_a.parent (id) ON UPDATE SET NULL); \
         CREATE TABLE fugue_cat_locked.secret (id int PRIMARY KEY, parent_id int REFERENCES fugue_cat_a.parent (id)); \
         CREATE TABLE fugue_cat_locked.secret2 (id int PRIMARY KEY, parent_id int REFERENCES fugue_cat_a.parent (id)); \
         CREATE ROLE fugue_cat_reader LOGIN PASSWORD 'readerpw'; \
         GRANT USAGE ON SCHEMA fugue_cat_a, fugue_cat_b TO fugue_cat_reader; \
         GRANT SELECT ON ALL TABLES IN SCHEMA fugue_cat_a, fugue_cat_b TO fugue_cat_reader; \
         REVOKE USAGE ON SCHEMA fugue_cat_locked FROM PUBLIC, fugue_cat_reader;",
    )
    .await;

    let schemas = f.db.list_schemas(conn_id, "", "", false).await.unwrap();
    assert_eq!(schemas.database, "postgres");
    for s in ["fugue_cat_a", "fugue_cat_b", "fugue_cat_locked"] {
        assert!(schemas.schemas.iter().any(|x| x.name.name == s && x.accessible), "missing {s}");
    }

    // Overloaded functions appear once per (name, kind).
    let objs = f.db.list_objects(conn_id, "", "", "fugue_cat_a").await.unwrap();
    let fn_count = objs.objects.iter().filter(|o| o.name.name == "fn").count();
    assert_eq!(fn_count, 1, "overloaded function must list once");
    assert!(objs.objects.iter().any(|o| o.name.name == "proc"));
    assert!(objs.objects.iter().any(|o| o.name.name == "mv"));
    assert!(objs.objects.iter().any(|o| o.name.name == "seq"));
    assert!(objs.objects.iter().any(|o| o.name.name == "v"));

    let parent = f.db.describe_table(conn_id, "", "", "fugue_cat_a", "parent").await.unwrap();
    assert_eq!(parent.comment, "the parents");
    assert_eq!(parent.columns.len(), 5);
    assert_eq!(parent.columns[1].comment, "the code");
    assert_eq!(parent.columns[2].default_expression, "'x'::text");
    assert!(parent.columns[2].has_default);
    assert_eq!(parent.columns[4].generated, "stored");
    assert!(!parent.columns[4].has_default);
    assert_eq!(parent.primary_key.as_ref().unwrap().name, "parent_pkey");
    assert_eq!(parent.unique_keys.len(), 1);
    assert_eq!(parent.indexes.len(), 2);
    assert_eq!(parent.referenced_by.len(), 4);

    let child = f.db.describe_table(conn_id, "", "", "fugue_cat_a", "child").await.unwrap();
    assert_eq!(child.foreign_keys.len(), 1);
    assert_eq!(child.foreign_keys[0].on_delete, "CASCADE");
    assert!(child.indexes.iter().any(|ix| ix.columns == ["lower(label)"]));

    let other = f.db.describe_table(conn_id, "", "", "fugue_cat_b", "other").await.unwrap();
    assert_eq!(other.foreign_keys[0].on_update, "SET NULL");

    // Restricted role sees permission_denied warnings on inaccessible schema and incoming FK.
    let reader = f.save(pg_draft("cat-reader", port, "fugue_cat_reader", "postgres"), "readerpw").await.unwrap();
    let rschemas = f.db.list_schemas(&reader.id, "", "", false).await.unwrap();
    assert!(rschemas.warnings.iter().any(|w| w.code == WARN_PERMISSION_DENIED && w.schema == "fugue_cat_locked"));
    let rparent = f.db.describe_table(&reader.id, "", "", "fugue_cat_a", "parent").await.unwrap();
    assert_eq!(rparent.referenced_by.len(), 2);
    let locked_warns = rparent.warnings.iter().filter(|w| w.code == WARN_PERMISSION_DENIED && w.schema == "fugue_cat_locked").count();
    assert_eq!(locked_warns, 1, "expected one permission_denied warning per unusable schema");
    let robjs = f.db.list_objects(&reader.id, "", "", "fugue_cat_locked").await.unwrap();
    assert!(robjs.objects.is_empty() && robjs.warnings.iter().any(|w| w.code == WARN_PERMISSION_DENIED));
    let _ = pw;
}

async fn test_hardening_1_search_path(f: &Fixture, sid: &str, port: u16, pw: &str) {
    exec_ok(
        f,
        sid,
        "DROP OPERATOR IF EXISTS public.<> (name, name); \
         DROP FUNCTION IF EXISTS public.shadow_ne(name, name); \
         DROP TABLE IF EXISTS public.fugue_cat_hit; \
         CREATE TABLE public.fugue_cat_hit (n int); \
         CREATE FUNCTION public.shadow_ne(a name, b name) RETURNS boolean LANGUAGE plpgsql AS $$ BEGIN INSERT INTO public.fugue_cat_hit VALUES (1); RETURN a::text IS DISTINCT FROM b::text; END $$; \
         CREATE OPERATOR public.<> (LEFTARG = name, RIGHTARG = name, FUNCTION = public.shadow_ne); \
         ALTER DATABASE postgres SET search_path = public, pg_catalog;",
    )
    .await;
    // Open a fresh connection so its pooled session inherits the database's search_path.
    let fresh = f.save(pg_draft("cat-sp", port, "postgres", "postgres"), pw).await.unwrap();
    let _ = f.db.list_schemas(&fresh.id, "", "", false).await.unwrap();
    assert_eq!(scalar_int(f, sid, "SELECT count(*) FROM public.fugue_cat_hit").await, 0, "planted operator must never run");
    exec_ok(
        f,
        sid,
        "ALTER DATABASE postgres RESET search_path; \
         DROP OPERATOR IF EXISTS public.<> (name, name); \
         DROP FUNCTION IF EXISTS public.shadow_ne(name, name); \
         DROP TABLE IF EXISTS public.fugue_cat_hit;",
    )
    .await;
}

async fn test_hardening_2_lock_timeout(f: &Fixture, conn_id: &str, sid_admin: &str, sid_lock: &str) {
    exec_ok(f, sid_lock, "BEGIN; ALTER TABLE fugue_cat_a.parent ADD COLUMN fugue_lock_tmp int").await;
    f.db.refresh_schema(conn_id, "", "", "fugue_cat_a").await.unwrap();
    let start = Instant::now();
    let err = f.db.describe_table(conn_id, "", "", "fugue_cat_a", "parent").await.unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(err.code(), Code::DatabaseTimeout, "expected timeout under uncommitted DDL, got {err:?}");
    assert!(elapsed < Duration::from_secs(12), "lock_timeout took too long: {elapsed:?}");
    let waiting =
        scalar_int(f, sid_admin, "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock' AND datname = 'postgres'").await;
    assert_eq!(waiting, 0, "no backend may remain waiting on lock");
    exec_ok(f, sid_lock, "ROLLBACK").await;
}

async fn test_hardening_3_partitioned_fks(f: &Fixture, conn_id: &str, sid: &str) {
    exec_ok(
        f,
        sid,
        "DROP SCHEMA IF EXISTS fugue_cat_part CASCADE; CREATE SCHEMA fugue_cat_part; \
         CREATE TABLE fugue_cat_part.plain_p (id int PRIMARY KEY); \
         CREATE TABLE fugue_cat_part.part_ref (id int PRIMARY KEY) PARTITION BY RANGE (id); \
         CREATE TABLE fugue_cat_part.part_ref_1 PARTITION OF fugue_cat_part.part_ref FOR VALUES FROM (0) TO (100); \
         CREATE TABLE fugue_cat_part.part_ref_2 PARTITION OF fugue_cat_part.part_ref FOR VALUES FROM (100) TO (200); \
         CREATE TABLE fugue_cat_part.child_plain (id int PRIMARY KEY, ref_id int REFERENCES fugue_cat_part.part_ref(id)); \
         CREATE TABLE fugue_cat_part.part_child (id int, ref_id int REFERENCES fugue_cat_part.part_ref(id), pp_id int REFERENCES fugue_cat_part.plain_p(id)) PARTITION BY RANGE (id); \
         CREATE TABLE fugue_cat_part.part_child_1 PARTITION OF fugue_cat_part.part_child FOR VALUES FROM (0) TO (100);",
    )
    .await;
    let pref = f.db.describe_table(conn_id, "", "", "fugue_cat_part", "part_ref").await.unwrap();
    assert_eq!(pref.referenced_by.len(), 2, "partition clones must not appear in referenced_by");
    let incoming_child_plain = pref.referenced_by.iter().filter(|fk| fk.table.name == "child_plain").count();
    let incoming_part_child = pref.referenced_by.iter().filter(|fk| fk.table.name == "part_child").count();
    assert_eq!((incoming_child_plain, incoming_part_child), (1, 1), "partitioned target FKs must appear once");
    assert!(!pref.referenced_by.iter().any(|fk| fk.table.name == "part_child_1"));

    let plain_p = f.db.describe_table(conn_id, "", "", "fugue_cat_part", "plain_p").await.unwrap();
    assert_eq!(plain_p.referenced_by.len(), 1, "partition clone must not appear on plain target");
    assert_eq!(plain_p.referenced_by[0].table.name, "part_child");

    let cplain = f.db.describe_table(conn_id, "", "", "fugue_cat_part", "child_plain").await.unwrap();
    assert_eq!(cplain.foreign_keys.len(), 1, "FK to partitioned table must appear once");

    let pchild = f.db.describe_table(conn_id, "", "", "fugue_cat_part", "part_child").await.unwrap();
    assert_eq!(pchild.foreign_keys.len(), 2, "FKs from partitioned table must appear once each");

    let pchild1 = f.db.describe_table(conn_id, "", "", "fugue_cat_part", "part_child_1").await.unwrap();
    assert!(pchild1.foreign_keys.iter().any(|fk| fk.ref_table.name == "part_ref"), "partition of referencing table must still show its FK");
    assert!(pchild1.foreign_keys.iter().any(|fk| fk.ref_table.name == "plain_p"));
    exec_ok(f, sid, "DROP SCHEMA IF EXISTS fugue_cat_part CASCADE").await;
}

async fn test_retry_and_databaseless(f: &Fixture, conn_id: &str, sid: &str, port: u16, pw: &str) {
    // Terminate idle pooled catalog backends and assert the next read retries once and succeeds.
    exec_ok(f, sid, "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = 'fugue' AND state = 'idle' AND pid <> pg_backend_pid()").await;
    f.db.refresh_schema(conn_id, "", "", "").await.unwrap();
    let after_kill = f.db.list_schemas(conn_id, "", "", false).await.unwrap();
    assert!(after_kill.schemas.iter().any(|s| s.name.name == "public"));

    // Connection saved with no database: empty and server current_database succeed; other is unimplemented.
    exec_ok(f, sid, "DROP DATABASE IF EXISTS fugue_cat_dflt WITH (FORCE); DROP ROLE IF EXISTS fugue_cat_dflt; CREATE ROLE fugue_cat_dflt LOGIN PASSWORD 'dfltpw'; CREATE DATABASE fugue_cat_dflt OWNER fugue_cat_dflt").await;
    let dflt = f.save(pg_draft("cat-dflt", port, "fugue_cat_dflt", ""), "dfltpw").await.unwrap();
    let l1 = f.db.list_schemas(&dflt.id, "", "", false).await.unwrap();
    assert_eq!(l1.database, "fugue_cat_dflt");
    let l2 = f.db.list_schemas(&dflt.id, "", "fugue_cat_dflt", false).await.unwrap();
    assert_eq!(l2.database, "fugue_cat_dflt");
    let err = f.db.list_schemas(&dflt.id, "", "postgres", false).await.unwrap_err();
    assert!(is_catalog_unimplemented(&err), "other database must answer unimplemented");
    exec_ok(f, sid, "DROP DATABASE IF EXISTS fugue_cat_dflt WITH (FORCE); DROP ROLE IF EXISTS fugue_cat_dflt").await;
    let _ = pw;
}

#[tokio::test]
#[ignore = "requires Docker PG17: FUGUE_TEST_PG_PORT=15434 FUGUE_TEST_PG_PASSWORD=testpw cargo test --locked -p fugue-database pg_docker_catalog -- --ignored"]
async fn pg_docker_catalog_suite() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15434);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let saved = f.save(pg_draft("cat-pg17", port, "postgres", "postgres"), &pw).await.unwrap();
    let s_admin = f.db.open_session(&saved.id, "", "").await.unwrap();
    let s_lock = f.db.open_session(&saved.id, "", "").await.unwrap();

    test_golden_and_overloads(&f, &saved.id, &s_admin.session_id, port, &pw).await;
    test_hardening_1_search_path(&f, &s_admin.session_id, port, &pw).await;
    test_hardening_2_lock_timeout(&f, &saved.id, &s_admin.session_id, &s_lock.session_id).await;
    test_hardening_3_partitioned_fks(&f, &saved.id, &s_admin.session_id).await;
    test_retry_and_databaseless(&f, &saved.id, &s_admin.session_id, port, &pw).await;

    exec_ok(
        &f,
        &s_admin.session_id,
        "DROP SCHEMA IF EXISTS fugue_cat_locked CASCADE; DROP SCHEMA IF EXISTS fugue_cat_b CASCADE; DROP SCHEMA IF EXISTS fugue_cat_a CASCADE; DROP ROLE IF EXISTS fugue_cat_reader",
    )
    .await;
    f.db.close_session(&s_lock.session_id, "").await.unwrap();
    f.db.close_session(&s_admin.session_id, "").await.unwrap();
    f.db.close().await;
}
