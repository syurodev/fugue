//! Real PostgreSQL 17 integration tests for FUG-731 part A agent database read tools.
//!
//! Run with:
//!   docker run --rm -d --name fugue-pg17-agent-read -e POSTGRES_PASSWORD=testpw -p 15436:5432 postgres:17
//!   FUGUE_TEST_PG_PORT=15436 FUGUE_TEST_PG_PASSWORD=testpw \
//!     cargo test --manifest-path core/Cargo.toml --locked -p fugue-database pg_docker_agent -- --ignored --nocapture

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio_util::sync::CancellationToken;

use super::{draft, Fixture};
use crate::agent::{AgentCall, AgentLimits, AgentTextMask, PG_AGENT_PLAN_RELS_SQL, PG_AGENT_ROLE_SQL};
use crate::{Auth, RunInput, ScopeKind, SslChoice, SslMode};

#[path = "pg_docker_agent_b.rs"]
mod b_tests;
#[path = "pg_docker_agent_plan.rs"]
mod plan_tests;

const WS: &str = "ws-agent-pg";

fn pg_draft(name: &str, port: u16, user: &str, label: &str, sensitive: Vec<&str>) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = user.to_owned();
    d.settings.database = "postgres".to_owned();
    d.settings.env_label = label.to_owned();
    d.settings.sensitive_columns = sensitive.into_iter().map(str::to_owned).collect();
    d.scope_kind = Some(ScopeKind::Workspace);
    d.workspace_id = WS.to_owned();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn call_of<'a>(conn: &'a crate::Connection, sql: &'a str, limits: AgentLimits) -> AgentCall<'a> {
    let mask: AgentTextMask = Arc::new(|s: &str| s.replace("HOST_SECRET_VAL", "[MASKED]"));
    AgentCall { conn, workspace_id: WS, session_id: "sess-pg17", sql, limits, mask: Some(mask), cancel: CancellationToken::new() }
}

async fn exec_ok(f: &Fixture, sid: &str, sql: &str) {
    let out =
        f.db.run_query(RunInput {
            session_id: sid.to_owned(),
            workspace_id: WS.to_owned(),
            sql: sql.to_owned(),
            page_rows: 0,
            acknowledged_warning: false,
        })
        .await
        .unwrap();
    for r in &out.results {
        assert!(r.error.is_none(), "setup sql failed: {sql}: {:?}", r.error);
    }
}

async fn setup_schema(f: &Fixture, sid: &str) {
    exec_ok(
        f,
        sid,
        "DROP SCHEMA IF EXISTS fugue_ag CASCADE; \
         DROP ROLE IF EXISTS fugue_modest; \
         CREATE ROLE fugue_modest LOGIN PASSWORD 'modestpw'; \
         CREATE SCHEMA fugue_ag; \
         CREATE TABLE fugue_ag.users (id int PRIMARY KEY, name text NOT NULL, secret text NOT NULL); \
         INSERT INTO fugue_ag.users VALUES (1, 'alice', 'top-secret'), (2, 'bob', 'HOST_SECRET_VAL'); \
         CREATE VIEW fugue_ag.v_users AS SELECT id, name FROM fugue_ag.users; \
         CREATE TABLE fugue_ag.parent_p (id int NOT NULL, email text NOT NULL, note text NOT NULL) PARTITION BY RANGE (id); \
         CREATE TABLE fugue_ag.leaf_a PARTITION OF fugue_ag.parent_p FOR VALUES FROM (0) TO (10); \
         CREATE TABLE fugue_ag.leaf_b PARTITION OF fugue_ag.parent_p FOR VALUES FROM (10) TO (20); \
         INSERT INTO fugue_ag.parent_p VALUES (1, 'a@example.com', 'ok1'), (11, 'b@example.com', 'ok2'); \
         GRANT USAGE ON SCHEMA fugue_ag TO fugue_modest; \
         GRANT SELECT ON ALL TABLES IN SCHEMA fugue_ag TO fugue_modest;",
    )
    .await;
}

async fn test_role_and_sql_constants(f: &Fixture, port: u16, pw: &str, admin_sid: &str) {
    // Verify PG_AGENT_ROLE_SQL and PG_AGENT_SOURCES_SQL execute cleanly on PG17.
    let role_out =
        f.db.run_query(RunInput {
            session_id: admin_sid.to_owned(),
            workspace_id: WS.to_owned(),
            sql: PG_AGENT_ROLE_SQL.to_owned(),
            page_rows: 1,
            acknowledged_warning: false,
        })
        .await
        .unwrap();
    assert!(role_out.results[0].error.is_none(), "PG_AGENT_ROLE_SQL failed: {:?}", role_out.results[0].error);
    let plan_sql_check =
        f.db.run_query(RunInput {
            session_id: admin_sid.to_owned(),
            workspace_id: WS.to_owned(),
            sql: format!("PREPARE _fugue_plan_check AS {PG_AGENT_PLAN_RELS_SQL}"),
            page_rows: 1,
            acknowledged_warning: false,
        })
        .await
        .unwrap();
    assert!(plan_sql_check.results[0].error.is_none(), "PG_AGENT_PLAN_RELS_SQL failed: {:?}", plan_sql_check.results[0].error);
    exec_ok(f, admin_sid, "DEALLOCATE _fugue_plan_check").await;

    // Superuser on dev -> allowed with role_note; on uat/prod/custom -> refused.
    for (label, expect_ok) in [("dev", true), ("uat", false), ("prod", false), ("custom", false)] {
        let c = f.save(pg_draft(&format!("su-{label}"), port, "postgres", label, vec![]), pw).await.unwrap();
        let res = f.db.agent_query(call_of(&c, "SELECT 1", AgentLimits::default())).await;
        if expect_ok {
            let ok = res.unwrap();
            assert!(ok.role_note.is_some(), "dev superuser must carry role_note");
        } else {
            assert_eq!(res.unwrap_err().code(), Code::DatabaseAgentRefused, "label {label} must refuse superuser");
        }
    }

    // Modest role on prod -> allowed with no role_note.
    let modest_prod = f.save(pg_draft("mod-prod", port, "fugue_modest", "prod", vec![]), "modestpw").await.unwrap();
    let ok = f.db.agent_query(call_of(&modest_prod, "SELECT name FROM fugue_ag.users ORDER BY id", AgentLimits::default())).await.unwrap();
    assert!(ok.error.is_none(), "modest_prod query failed: {:?} (msg={:?})", ok.error, ok.error.as_ref().map(|e| &e.message));
    assert!(ok.role_note.is_none(), "modest role must have no role_note");
    assert_eq!(ok.rows.len(), 2);

    let _ = f.db.list_history(&modest_prod.id, WS, "", 0).await.unwrap();
    let hist = f.db.list_history(&modest_prod.id, WS, "", 10).await.unwrap();
    assert!(hist.iter().any(|h| h.source == "agent"), "history must record by_agent = true");
}

async fn test_read_only_and_explain(f: &Fixture, port: u16, pw: &str) {
    let c = f.save(pg_draft("ro-test", port, "postgres", "dev", vec!["fugue_ag.users.secret"]), pw).await.unwrap();
    // Classifier refuses write.
    assert_eq!(
        f.db.agent_query(call_of(&c, "INSERT INTO fugue_ag.users VALUES (9, 'x', 'y')", AgentLimits::default())).await.unwrap_err().code(),
        Code::DatabaseAgentRefused
    );
    // DBA-E03: bypassing classifier still fails inside BEGIN READ ONLY on PG17.
    let unchecked =
        f.db.agent_run_unchecked_read_only(call_of(&c, "INSERT INTO fugue_ag.users VALUES (9, 'x', 'y')", AgentLimits::default()))
            .await
            .unwrap();
    let err = unchecked.error.unwrap();
    assert_eq!(err.sql_state, "25006", "expected read_only_sql_transaction");
    assert!(err.message.contains("withheld"), "error text must be withheld when sensitive patterns exist: {}", err.message);

    // EXPLAIN (ANALYZE) DELETE refused.
    assert_eq!(
        f.db.agent_explain(call_of(&c, "(ANALYZE) DELETE FROM fugue_ag.users", AgentLimits::default())).await.unwrap_err().code(),
        Code::DatabaseAgentRefused
    );
    // Plain EXPLAIN succeeds and masks plan lines whole because sensitive patterns exist.
    let ex = f.db.agent_explain(call_of(&c, "SELECT id FROM fugue_ag.users", AgentLimits::default())).await.unwrap();
    assert!(ex.error.is_none());
    assert!(!ex.rows.is_empty());
    assert!(ex.rows[0][0].as_deref().is_some_and(|s| s.starts_with("«redacted:")));
}

async fn test_masking_lineage_and_error_withholding(f: &Fixture, port: u16, pw: &str) {
    let c = f
        .save(
            pg_draft(
                "mask-test",
                port,
                "postgres",
                "dev",
                vec!["fugue_ag.users.secret", "fugue_ag.leaf_a.email", "fugue_ag.parent_p.note"],
            ),
            pw,
        )
        .await
        .unwrap();

    let sql = "SELECT id, name, secret, name AS alias_name, (name || '!') AS expr, u AS whole_row FROM fugue_ag.users u ORDER BY id";
    let res = f.db.agent_query(call_of(&c, sql, AgentLimits::default())).await.unwrap();
    let r = &res.rows[0];
    assert_eq!(r[0].as_deref(), Some("1"));
    assert_eq!(r[1].as_deref(), Some("alice"));
    assert!(r[2].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "direct sensitive col");
    assert_eq!(r[3].as_deref(), Some("alice"), "alias of safe column stays visible");
    assert!(r[4].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "expression must be masked");
    assert!(r[5].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "whole row must be masked");

    // UNION, recursive CTE, and view must all be masked (no single ordinary table source).
    for q in [
        "SELECT name FROM fugue_ag.users UNION SELECT name FROM fugue_ag.users",
        "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 2) SELECT n FROM r",
        "SELECT name FROM fugue_ag.v_users",
    ] {
        let out = f.db.agent_query(call_of(&c, q, AgentLimits::default())).await.unwrap();
        assert!(out.rows[0][0].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "must mask: {q}");
    }

    // Descendant masking: pattern on leaf_a.email queried through parent_p.
    let via_parent =
        f.db.agent_query(call_of(&c, "SELECT id, email FROM fugue_ag.parent_p ORDER BY id", AgentLimits::default())).await.unwrap();
    assert_eq!(via_parent.rows[0][0].as_deref(), Some("1"));
    assert!(via_parent.rows[0][1].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "descendant pattern must mask parent query");

    // Ancestor masking: pattern on parent_p.note queried through leaf_b.
    let via_leaf = f.db.agent_query(call_of(&c, "SELECT id, note FROM fugue_ag.leaf_b ORDER BY id", AgentLimits::default())).await.unwrap();
    assert_eq!(via_leaf.rows[0][0].as_deref(), Some("11"));
    assert!(via_leaf.rows[0][1].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "ancestor pattern must mask leaf query");
}

async fn test_caps_portal_stop_and_timeout(f: &Fixture, port: u16, pw: &str, admin_sid: &str) {
    let c = f.save(pg_draft("caps-test", port, "postgres", "dev", vec![]), pw).await.unwrap();

    // Row cap (200) on 1,000,000-row stream: stops via portal and leaves no backend running.
    let many =
        f.db.agent_query(call_of(&c, "SELECT g, 'fugue_agent_cap_marker' FROM generate_series(1, 1000000) g", AgentLimits::default()))
            .await
            .unwrap();
    assert_eq!(many.rows.len(), 200);
    assert!(many.truncated);
    assert_eq!(many.total_rows, -1);

    let active =
        f.db.run_query(RunInput {
            session_id: admin_sid.to_owned(),
            workspace_id: WS.to_owned(),
            sql: "SELECT count(*)::int FROM pg_catalog.pg_stat_activity WHERE state = 'active' AND pid <> pg_catalog.pg_backend_pid() AND query LIKE '%fugue_agent_cap_marker%'"
                .to_owned(),
            page_rows: 1,
            acknowledged_warning: false,
        })
        .await
        .unwrap();
    assert_eq!(active.results[0].rows[0][0].int_value, 0, "portal close must stop statement on server");

    // Byte cap (32 KiB) & cell cap (4 KiB).
    let wide =
        f.db.agent_query(call_of(&c, "SELECT repeat('x', 8000) FROM generate_series(1, 100)", AgentLimits::default())).await.unwrap();
    assert!(wide.truncated);
    assert!(wide.rows[0][0].as_deref().unwrap().len() <= 4096);
    assert!(wide.rows.len() <= 10);

    // Statement timeout (short test limit).
    let short = AgentLimits { timeout: Duration::from_millis(200), ..AgentLimits::default() };
    let slow = f.db.agent_query(call_of(&c, "SELECT count(*) FROM generate_series(1, 50000000) a", short)).await.unwrap();
    assert_eq!(slow.error.as_ref().map(|e| e.code), Some(Code::DatabaseTimeout), "{slow:?}");
}

async fn test_unreadable_role_and_failed_lookup(f: &Fixture, port: u16, pw: &str, admin_id: &str, admin_sid: &str) {
    // Unreadable role: temporarily revoke SELECT on pg_roles from PUBLIC, capture results,
    // restore immediately before asserting.
    let mod_prod = f.save(pg_draft("unr-prod", port, "fugue_modest", "prod", vec![]), "modestpw").await.unwrap();
    let mod_dev = f.save(pg_draft("unr-dev", port, "fugue_modest", "dev", vec![]), "modestpw").await.unwrap();
    exec_ok(f, admin_sid, "REVOKE SELECT ON pg_catalog.pg_roles FROM PUBLIC;").await;
    let r_prod = f.db.agent_query(call_of(&mod_prod, "SELECT 1", AgentLimits::default())).await;
    let r_dev = f.db.agent_query(call_of(&mod_dev, "SELECT 1", AgentLimits::default())).await;
    exec_ok(f, admin_sid, "GRANT SELECT ON pg_catalog.pg_roles TO PUBLIC;").await;
    assert_eq!(r_prod.unwrap_err().code(), Code::DatabaseAgentRefused, "unreadable role must be refused outside dev");
    let dev_ok = r_dev.unwrap();
    assert!(dev_ok.role_note.is_some(), "unreadable role on dev must carry role_note");

    // Failed source lookup: lock pg_inherits from a second session so the pooled lookup fails;
    // with any sensitive pattern configured, even a safe column must be masked (fail closed).
    let mask_conn = f.save(pg_draft("fail-src", port, "postgres", "dev", vec!["fugue_ag.users.secret"]), pw).await.unwrap();
    let lock_sess = f.db.open_session(admin_id, WS, "").await.unwrap();
    exec_ok(f, &lock_sess.session_id, "BEGIN; LOCK TABLE pg_catalog.pg_inherits IN ACCESS EXCLUSIVE MODE;").await;
    let masked = f.db.agent_query(call_of(&mask_conn, "SELECT name FROM fugue_ag.users ORDER BY id", AgentLimits::default())).await;
    let _ = f.db.rollback(&lock_sess.session_id, WS).await.unwrap();
    f.db.close_session(&lock_sess.session_id, WS).await.unwrap();
    let res = masked.unwrap();
    assert!(res.error.is_none(), "{:?}", res.error);
    assert!(res.rows[0][0].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "failed lookup must fail closed: {:?}", res.rows[0]);
}

#[tokio::test]
#[ignore = "requires Docker PG17: FUGUE_TEST_PG_PORT=15436 FUGUE_TEST_PG_PASSWORD=testpw cargo test --locked -p fugue-database pg_docker_agent -- --ignored"]
async fn pg_docker_agent_suite() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15436);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let admin = f.save(pg_draft("agent-admin", port, "postgres", "dev", vec![]), &pw).await.unwrap();
    let s = f.db.open_session(&admin.id, WS, "").await.unwrap();

    setup_schema(&f, &s.session_id).await;
    test_role_and_sql_constants(&f, port, &pw, &s.session_id).await;
    test_read_only_and_explain(&f, port, &pw).await;
    test_masking_lineage_and_error_withholding(&f, port, &pw).await;
    test_caps_portal_stop_and_timeout(&f, port, &pw, &s.session_id).await;
    test_unreadable_role_and_failed_lookup(&f, port, &pw, &admin.id, &s.session_id).await;
    plan_tests::run_plan_and_review_tests(&f, port, &pw, &s.session_id).await;
    Box::pin(b_tests::run_part_b_tests(&f, port, &pw, &s.session_id)).await;

    exec_ok(
        &f,
        &s.session_id,
        "DROP SCHEMA IF EXISTS fugue_ag CASCADE; DROP ROLE IF EXISTS fugue_modest; DROP ROLE IF EXISTS fugue_su_member;",
    )
    .await;
    f.db.close_session(&s.session_id, WS).await.unwrap();
    f.db.close().await;
}
