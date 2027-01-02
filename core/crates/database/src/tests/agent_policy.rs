//! Unit tests for agent database policy (layers 1–3), credential-hash masking,
//! mask-before-4KiB-cut cell truncation, and fail-closed sensitive-column decisions.

use std::sync::Arc;

use fugue_platform::errcode::Code;

use super::draft;
use crate::agent::{
    agent_pattern_valid, cut_masked_cell, evaluate_plan_json, mask_credential_hashes, sensitive_mask, AgentColumnSource, AgentTextMask,
    AGENT_MAX_SQL_BYTES,
};
use crate::validate::normalize;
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
    let identified_doubled = "IDENTIFIED BY 'ab''cd'";
    let identified_escaped = r"IDENTIFIED BY 'ab\'cd'";

    for sample in [mysql_hash, md5_hash, scram, oracle_like, identified, identified_doubled, identified_escaped] {
        let out = mask_credential_hashes(&format!("val={sample} end"));
        assert!(!out.contains(sample), "leaked {sample} in {out}");
        assert!(!out.contains("cd'"), "leaked tail of escaped literal in {out}");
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
        lineage_overflow: false,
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

    // Item 5 / round 2 item 2: malformed patterns (including per-part spaces) mask every column.
    for bad in [
        "users.email",
        "email",
        "a.b.c.d",
        " public.users.email",
        "public.users.email ",
        "public.users. email",
        "public . users . email",
        "public..email",
    ] {
        assert!(!agent_pattern_valid(bad), "pattern should be invalid: {bad:?}");
        let bad_conn = pg_conn(vec![bad]);
        let safe = src("public", "other", "id", "r");
        assert_eq!(sensitive_mask(&bad_conn, &[safe], false), vec![true], "bad pattern must fail closed: {bad:?}");
    }

    // Save trims each part, drops whitespace-only entries, and keeps empty "" rejected for Go parity.
    let mut trimmed = draft("trim-test");
    trimmed.settings.sensitive_columns = vec![" public . users . email ".to_owned(), "   ".to_owned()];
    assert_eq!(normalize(&trimmed).unwrap().settings.sensitive_columns, vec!["public.users.email".to_owned()]);
    let mut empty_entry = draft("empty-entry");
    empty_entry.settings.sensitive_columns = vec!["".to_owned()];
    assert!(normalize(&empty_entry).is_err());
}

#[test]
fn plan_json_walker_enforces_operator_allow_list() {
    let single = r#"[{"Plan":{"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"}}]"#;
    let c = evaluate_plan_json(single).unwrap();
    assert_eq!(c.scans, vec![("public".to_owned(), "users".to_owned())]);
    assert!(!c.has_disallowed && !c.has_duplicate_scan);

    let self_join = r#"[{"Plan":{"Node Type":"Nested Loop","Plans":[
        {"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"},
        {"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"}
    ]}}]"#;
    let sj = evaluate_plan_json(self_join).unwrap();
    assert!(sj.has_disallowed && sj.has_duplicate_scan);

    let init_plan = r#"[{"Plan":{"Node Type":"Limit","Plans":[
        {"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"},
        {"Node Type":"Aggregate","Parent Relationship":"InitPlan","Subplan Name":"InitPlan 1",
         "Plans":[{"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"}]}
    ]}}]"#;
    assert!(evaluate_plan_json(init_plan).unwrap().has_disallowed);

    let fn_scan = r#"[{"Plan":{"Node Type":"Function Scan","Function Name":"generate_series"}}]"#;
    assert!(evaluate_plan_json(fn_scan).unwrap().has_disallowed);

    let partitioned = r#"[{"Plan":{"Node Type":"Append","Plans":[
        {"Node Type":"Seq Scan","Schema":"public","Relation Name":"leaf_a"},
        {"Node Type":"Seq Scan","Schema":"public","Relation Name":"leaf_b"}
    ]}}]"#;
    let p = evaluate_plan_json(partitioned).unwrap();
    assert!(!p.has_disallowed && !p.has_duplicate_scan && p.scans.len() == 2);

    // Round 2 item 1: Foreign Scan is tracked as a scan; unnamed Foreign Scan & Custom Scan set has_unnameable_scan.
    let fscan = r#"[{"Plan":{"Node Type":"Foreign Scan","Schema":"public","Relation Name":"ft_secret"}}]"#;
    let fc = evaluate_plan_json(fscan).unwrap();
    assert_eq!(fc.scans, vec![("public".to_owned(), "ft_secret".to_owned())]);
    assert!(!fc.has_unnameable_scan);

    let fjoin = r#"[{"Plan":{"Node Type":"Foreign Scan"}}]"#;
    assert!(evaluate_plan_json(fjoin).unwrap().has_unnameable_scan);

    let custom = r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ext"}}]"#;
    assert!(evaluate_plan_json(custom).unwrap().has_unnameable_scan);

    let named_tuplestore = r#"[{"Plan":{"Node Type":"Named Tuplestore Scan","Relation Name":"new_rows"}}]"#;
    assert!(evaluate_plan_json(named_tuplestore).unwrap().has_unnameable_scan);

    // Part 0.2: WorkTable Scan and Table Function Scan count as disallowed only (not unnameable).
    for node in [
        r#"[{"Plan":{"Node Type":"WorkTable Scan","CTE Name":"r"}}]"#,
        r#"[{"Plan":{"Node Type":"Table Function Scan","Function Name":"json_table"}}]"#,
    ] {
        let wc = evaluate_plan_json(node).unwrap();
        assert!(wc.has_disallowed, "must mark disallowed: {node}");
        assert!(!wc.has_unnameable_scan, "must not mark unnameable: {node}");
    }

    assert!(evaluate_plan_json("not json").is_none());
    assert!(evaluate_plan_json("[{}]").is_none());
}

#[test]
fn mask_url_credentials_and_password_kv_table() {
    use crate::agent::mask_agent_text;
    let cases = [
        // Unchanged URLs, ports, paths, queries, SQL strings, and compact JSON (Item 2).
        ("https://medium.com/@alice", "https://medium.com/@alice"),
        ("https://unpkg.com/@types/node", "https://unpkg.com/@types/node"),
        ("https://maps.google.com/maps/@10.7,106.6,15z", "https://maps.google.com/maps/@10.7,106.6,15z"),
        ("https://x.com?to=a@b.com", "https://x.com?to=a@b.com"),
        ("{\"u\":\"https://x.com\",\"e\":\"a@b.com\"}", "{\"u\":\"https://x.com\",\"e\":\"a@b.com\"}"),
        ("{\"u\":\"http://x.com:80\",\"e\":\"a@b.com\"}", "{\"u\":\"http://x.com:80\",\"e\":\"a@b.com\"}"),
        ("http://host:8080/p@q", "http://host:8080/p@q"),
        ("http://[::1]:8080/p@q", "http://[::1]:8080/p@q"),
        ("'https://x.com','a@b.com'", "'https://x.com','a@b.com'"),
        ("'https://x.com'||'a@b.com'", "'https://x.com'||'a@b.com'"),
        ("postgres://db.local/app", "postgres://db.local/app"),
        // Masked URL credentials (Item 2).
        ("postgres://u:pa/ss@h", "postgres://[secret:url-credentials]@h"),
        ("postgres://u:pa'ss@h", "postgres://[secret:url-credentials]@h"),
        ("postgres://u:p/a?ss#w@h", "postgres://[secret:url-credentials]@h"),
        ("postgres://u:p@ss@h", "postgres://[secret:url-credentials]@h"),
        ("postgres://u:pa\"ss@h", "postgres://[secret:url-credentials]@h"),
        ("postgres://token@host", "postgres://[secret:url-credentials]@host"),
        ("postgres://o'brien:pw@h", "postgres://[secret:url-credentials]@h"),
        ("redis://:pw/x@h", "redis://[secret:url-credentials]@h"),
        ("postgres://u:pw@[::1]:5432/db", "postgres://[secret:url-credentials]@[::1]:5432/db"),
        ("git+https://tok@gitlab.local/g/r@main", "git+https://[secret:url-credentials]@gitlab.local/g/r@main"),
        (
            "{\"dsn\":\"https://key@sentry.local/1\",\"email\":\"a@b.com\"}",
            "{\"dsn\":\"https://[secret:url-credentials]@sentry.local/1\",\"email\":\"a@b.com\"}",
        ),
        ("https://tok@github.com/org/repo.git@v1.0", "https://[secret:url-credentials]@github.com/org/repo.git@v1.0"),
        ("https://tok@h/cb?email=a@b.com", "https://[secret:url-credentials]@h/cb?email=a@b.com"),
        // password= values: empty, SQL conninfo, triple-quote, URL quote stop (Item 3).
        ("host=db password='' dbname=app", "host=db password='' dbname=app"),
        ("WHERE password = '' AND active ORDER BY id", "WHERE password = '' AND active ORDER BY id"),
        (r#"host=db password=\"\" dbname=app"#, r#"host=db password=\"\" dbname=app"#),
        ("host=db password='''a'' b' tail", "host=db password=[secret:password] tail"),
        ("host=db password=''dbl_q'' dbname=app", "host=db password=[secret:password] dbname=app"),
        (r#"host=db PASSWD=\"esc_q\" dbname=app"#, "host=db PASSWD=[secret:password] dbname=app"),
        (r#"{"url":"https://h/?password=abc","user":"bob"}"#, r#"{"url":"https://h/?password=[secret:password]","user":"bob"}"#),
        (
            "postgres://db.local/app?sslmode=require&password=q,v;a)l&user=a",
            "postgres://db.local/app?sslmode=require&password=[secret:password]&user=a",
        ),
        ("postgres://db.local/app?password=hash,val#frag", "postgres://db.local/app?password=[secret:password]#frag"),
        ("host=db password=kv,v;a)l dbname=app", "host=db password=[secret:password] dbname=app"),
        ("host=db password='quoted''val' dbname=app", "host=db password=[secret:password] dbname=app"),
        ("Server=db;Pwd=semi_val;Database=app", "Server=db;Pwd=[secret:password]"),
    ];
    for (input, expected) in cases {
        assert_eq!(mask_agent_text(input, None), expected, "input={input}");
    }

    // Item 4: 256 KiB of `?pwd=&` stays linear (no quadratic rescan).
    let mut big = String::with_capacity(256 * 1024 + 16);
    big.push_str("https://h/?");
    while big.len() < 256 * 1024 {
        big.push_str("pwd=&");
    }
    let start = std::time::Instant::now();
    let _ = mask_agent_text(&big, None);
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "256 KiB masking took {:?}", start.elapsed());
}

#[test]
fn schema_mask_keeps_ddl_with_password_columns_and_rebuilds_display() {
    use std::sync::Arc;
    let mask: crate::agent::AgentTextMask = Arc::new(|s: &str| s.replace("CANARY_DEF_VAL", "[M]").replace("bad\u{202E}name", "[CLEAN]"));
    let sql = "CREATE TABLE public.users (\n\
        id bigint NOT NULL,\n\
        password_changed_at timestamptz,\n\
        password_reset_token uuid DEFAULT 'CANARY_DEF_VAL'::uuid,\n\
        must_change_password boolean NOT NULL DEFAULT false\n\
    );";
    for has_patterns in [false, true] {
        let mut ddl = crate::catalog::Ddl { text: sql.to_owned(), has_hidden_characters: false, warnings: Vec::new() };
        crate::agent::mask_ddl(&mut ddl, Some(&mask), has_patterns);
        assert!(!ddl.text.contains("statement withheld"), "has_patterns={has_patterns}: {}", ddl.text);
        assert!(ddl.text.contains("password_changed_at") && ddl.text.contains("must_change_password"), "{}", ddl.text);
        assert!(!ddl.text.contains("CANARY_DEF_VAL"), "{}", ddl.text);
    }

    // Item 7: Ident.display is rebuilt from the masked raw name, not masked after escaping.
    let mut desc = crate::catalog::TableDescription {
        name: crate::catalog::Ident { name: "bad\u{202E}name".to_owned(), display: "bad\\u{202E}name".to_owned() },
        ..Default::default()
    };
    crate::agent::mask_table_desc(&mut desc, Some(&mask), false);
    assert_eq!(desc.name.name, "[CLEAN]");
    assert_eq!(desc.name.display, "[CLEAN]");
}
