//! Unit tests for agent database policy (layers 1–3), credential-hash masking,
//! mask-before-4KiB-cut cell truncation, and fail-closed sensitive-column decisions.

use std::sync::Arc;

use fugue_platform::errcode::Code;

use super::draft;
use crate::agent::{cut_masked_cell, mask_credential_hashes, sensitive_mask, AgentColumnSource, AgentTextMask, AGENT_MAX_SQL_BYTES};
use crate::{Database, Engine, SourceTable};

fn pg_conn(sensitive: Vec<&str>) -> crate::Connection {
    let mut d = draft("pg-agent-unit");
    d.settings.sensitive_columns = sensitive.into_iter().map(str::to_owned).collect();
    crate::Connection {
        id: "conn-1".to_owned(),
        settings: d.settings,
        engine: Engine::Postgres,
        port: 5432,
        auth: crate::Auth::UserPassword,
        save_mode: crate::SaveMode::Forever,
        ssl_mode: crate::SslMode::Disable,
        scope: crate::Scope { kind: crate::ScopeKind::Workspace, workspace_id: "w1".to_owned() },
        has_password: true,
        has_key_password: false,
        created_at: std::time::UNIX_EPOCH,
        updated_at: std::time::UNIX_EPOCH,
    }
}

#[test]
fn query_and_explain_policy_table() {
    let pg = pg_conn(vec![]);
    let mut my = pg.clone();
    my.engine = Engine::MySql;

    // Valid read statements.
    for sql in
        ["SELECT 1", "SELECT id FROM users;", "WITH c AS (SELECT 1) SELECT * FROM c", "TABLE users", "VALUES (1, 2)", "SHOW search_path"]
    {
        assert!(Database::agent_prepare_query(&pg, sql).is_ok(), "should allow query: {sql}");
    }

    // Valid explain statements.
    for sql in ["SELECT 1", "WITH c AS (SELECT 1) SELECT * FROM c", "TABLE users", "VALUES (1)"] {
        let out = Database::agent_prepare_explain(&pg, sql).unwrap();
        assert!(out.starts_with("EXPLAIN "), "{out}");
    }

    // Refused read statements: multi-statement, NUL, oversized, unknown, writes, denied names.
    let too_big = format!("SELECT '{}'", "a".repeat(AGENT_MAX_SQL_BYTES));
    for sql in [
        "",
        "SELECT 1; SELECT 2",
        "SELECT 1\0",
        too_big.as_str(),
        "SET search_path = public",
        "PREPARE p AS SELECT 1",
        "EXECUTE p",
        "CALL foo()",
        "DO $$ BEGIN END $$",
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1",
        "DELETE FROM t",
        "DROP TABLE t",
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        "SELECT pg_read_file('/etc/passwd')",
        "SELECT pg_catalog.\"pg_sleep\"(1)",
        "SELECT * FROM pg_authid",
        "SELECT * FROM pg_stats",
        "SELECT dblink('host=x', 'SELECT 1')",
        "SHOW ALL",
        "SHOW data_directory",
    ] {
        let err = Database::agent_prepare_query(&pg, sql).unwrap_err();
        assert_eq!(err.code(), Code::DatabaseAgentRefused, "query must refuse: {sql}");
    }

    // Refused explain statements: parenthesized options, ANALYZE, SHOW, writes.
    for sql in ["(ANALYZE) DELETE FROM t", "(SELECT 1)", "SHOW search_path", "DELETE FROM t"] {
        let err = Database::agent_prepare_explain(&pg, sql).unwrap_err();
        assert_eq!(err.code(), Code::DatabaseAgentRefused, "explain must refuse: {sql}");
    }

    // MySQL answers fixed "not supported yet".
    let my_err = Database::agent_prepare_query(&my, "SELECT 1").unwrap_err();
    assert!(my_err.message().contains("not supported yet"), "{my_err:?}");
    let my_ex = Database::agent_prepare_explain(&my, "SELECT 1").unwrap_err();
    assert!(my_ex.message().contains("not supported yet"), "{my_ex:?}");
}

#[test]
fn credential_hash_and_mask_before_cell_cut() {
    let mysql_hash = "*2470C0C06DEE42FD1618BB99005ADCA2EC9D1E19";
    let md5_hash = "md50123456789abcdef0123456789abcdef";
    let scram = "SCRAM-SHA-256$4096:salt==$stored:server";
    let oracle_like = "$A$005$abcdefghijklmnop";
    let identified = "IDENTIFIED BY PASSWORD 'supersecret'";

    for sample in [mysql_hash, md5_hash, scram, oracle_like, identified] {
        let out = mask_credential_hashes(&format!("val={sample} end"));
        assert!(!out.contains(sample), "leaked {sample} in {out}");
        assert!(out.contains("[secret:credential-hash]"), "{out}");
    }

    // Secret straddling the 4 KiB cell limit must be masked BEFORE cutting so no prefix leaks.
    let secret = "SECRET-STRADDLE-TOKEN-99887766554433221100";
    let prefix = "a".repeat(4090);
    let raw = format!("{prefix}{secret}tail");
    let host_mask: AgentTextMask = Arc::new(move |s: &str| s.replace(secret, "[REDACTED]"));
    let (cell, cut) = cut_masked_cell(&raw, false, 4096, Some(&host_mask));
    assert!(cut);
    assert_eq!(cell.len(), 4096);
    assert!(!cell.contains("SECRET"), "secret prefix leaked at cell boundary: {}", &cell[4085..]);
    assert!(cell.ends_with("[REDAC") || cell.contains("[RED"), "expected masked prefix: {}", &cell[4085..]);
}

#[test]
fn sensitive_mask_fail_closed_lineage_rules() {
    let src = |schema: &str, table: &str, column: &str, relkind: &str| AgentColumnSource {
        schema: schema.to_owned(),
        table: table.to_owned(),
        column: column.to_owned(),
        relkind: relkind.to_owned(),
        ancestors: Vec::new(),
        descendants: Vec::new(),
        failed: false,
    };

    // No sensitive pattern -> nothing masked.
    let none = pg_conn(vec![]);
    assert_eq!(sensitive_mask(&none, &[AgentColumnSource::default()], false), vec![false]);
    assert_eq!(sensitive_mask(&none, &[AgentColumnSource::default()], true), vec![false]);

    // With pattern: EXPLAIN always masked whole; computed / failed / view / system masked.
    let conn = pg_conn(vec!["public.secret_leaf.email", "public.parent.ssn"]);
    let computed = AgentColumnSource::default();
    let mut failed = src("public", "users", "name", "r");
    failed.failed = true;
    let view = src("public", "v_users", "name", "v");
    let sys = src("pg_catalog", "pg_class", "relname", "r");
    let clean = src("public", "users", "name", "r");

    let mut via_parent = src("public", "parent", "email", "p");
    via_parent.descendants.push(SourceTable { schema: "public".to_owned(), table: "secret_leaf".to_owned() });

    let mut via_child = src("public", "child", "ssn", "r");
    via_child.ancestors.push(SourceTable { schema: "public".to_owned(), table: "parent".to_owned() });

    assert_eq!(
        sensitive_mask(&conn, &[computed, failed, view, sys, clean.clone(), via_parent, via_child], false),
        vec![true, true, true, true, false, true, true]
    );
    assert_eq!(sensitive_mask(&conn, &[clean], true), vec![true]);
}
