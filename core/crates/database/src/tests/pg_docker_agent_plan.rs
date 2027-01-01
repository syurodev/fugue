//! Real PostgreSQL 17 tests for review items 1 (plan inspection, foreign table, matview),
//! 2 (superuser member), 4 (child with two parents; 100/256/257 partitions), and 10 (later row error).

use fugue_platform::errcode::Code;

use super::super::Fixture;
use super::{call_of, exec_ok, pg_draft};
use crate::agent::AgentLimits;

fn all_redacted(row: &[Option<String>]) -> bool {
    row.iter().all(|c| c.as_deref().is_some_and(|s| s.starts_with("«redacted:")))
}

async fn make_partitions(f: &Fixture, admin_sid: &str, start: usize, end: usize) {
    let mut sql = String::new();
    for i in start..end {
        sql.push_str(&format!("CREATE TABLE fugue_ag.hp_{i} PARTITION OF fugue_ag.hp FOR VALUES FROM ({i}) TO ({});", i + 1));
    }
    exec_ok(f, admin_sid, &sql).await;
}

pub(super) async fn run_plan_and_review_tests(f: &Fixture, port: u16, pw: &str, admin_sid: &str) {
    exec_ok(
        f,
        admin_sid,
        "DROP ROLE IF EXISTS fugue_su_member; \
         CREATE ROLE fugue_su_member LOGIN PASSWORD 'sumempw'; \
         GRANT postgres TO fugue_su_member; \
         CREATE TABLE fugue_ag.lookup2 (id int PRIMARY KEY, label text NOT NULL); \
         INSERT INTO fugue_ag.lookup2 VALUES (1, 'a'), (2, 'b'); \
         CREATE TABLE fugue_ag.safe_a (id int PRIMARY KEY, label text NOT NULL); \
         CREATE TABLE fugue_ag.safe_b (id int PRIMARY KEY, note text NOT NULL); \
         INSERT INTO fugue_ag.safe_a VALUES (1, 'alpha'); \
         INSERT INTO fugue_ag.safe_b VALUES (1, 'beta'); \
         CREATE TABLE fugue_ag.inh_a (id int, ssn text); \
         CREATE TABLE fugue_ag.inh_b (ssn text); \
         CREATE TABLE fugue_ag.inh_c () INHERITS (fugue_ag.inh_a, fugue_ag.inh_b); \
         INSERT INTO fugue_ag.inh_c VALUES (1, '999-00-1111'); \
         CREATE EXTENSION IF NOT EXISTS file_fdw; \
         DROP SERVER IF EXISTS fugue_ff CASCADE; \
         CREATE SERVER fugue_ff FOREIGN DATA WRAPPER file_fdw; \
         CREATE FOREIGN TABLE fugue_ag.ft_secret (id int, email text) SERVER fugue_ff OPTIONS (program 'printf \"1,s@example.com\\n\"', format 'csv'); \
         CREATE MATERIALIZED VIEW fugue_ag.mv_users AS SELECT id, secret FROM fugue_ag.users; \
         CREATE TABLE fugue_ag.hp (id int NOT NULL, label text NOT NULL) PARTITION BY RANGE (id);",
    )
    .await;

    // Member of a superuser role must be refused on prod.
    let su_mem = f.save(pg_draft("su-member-prod", port, "fugue_su_member", "prod", vec![]), "sumempw").await.unwrap();
    let err = f.db.agent_query(call_of(&su_mem, "SELECT 1", AgentLimits::default())).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused, "member of superuser role must be refused on prod");

    let c = f
        .save(
            pg_draft("plan-mask", port, "postgres", "dev", vec!["fugue_ag.users.secret", "fugue_ag.inh_b.ssn", "fugue_ag.ft_secret.email"]),
            pw,
        )
        .await
        .unwrap();

    for q in [
        "SELECT u.id, c1.id FROM fugue_ag.users u LEFT JOIN fugue_ag.users c1 ON c1.id = ascii(substr(u.secret, 1, 1))",
        "SELECT l.id FROM fugue_ag.users u JOIN fugue_ag.lookup2 l ON l.id = (CASE WHEN u.secret = 'top-secret' THEN 1 ELSE 2 END)",
        "SELECT id FROM fugue_ag.users WHERE id IN (SELECT id FROM fugue_ag.users WHERE secret LIKE 't%')",
        "SELECT id FROM fugue_ag.users u WHERE EXISTS (SELECT 1 FROM fugue_ag.users u2 WHERE u2.id = u.id AND u2.secret LIKE 't%')",
        "SELECT id FROM fugue_ag.users ORDER BY id LIMIT (SELECT CASE WHEN secret LIKE 't%' THEN 1 ELSE 2 END FROM fugue_ag.users LIMIT 1)",
        "SELECT id FROM fugue_ag.users ORDER BY id OFFSET (SELECT CASE WHEN secret LIKE 't%' THEN 0 ELSE 1 END FROM fugue_ag.users LIMIT 1)",
        "SELECT u.id FROM fugue_ag.users u, generate_series(1, CASE WHEN u.secret LIKE 't%' THEN 2 ELSE 1 END)",
        // Round 2 item 1: Foreign Scan joined with a harmless table must redact every column.
        "SELECT s.id, s.label FROM fugue_ag.safe_a s JOIN fugue_ag.ft_secret f ON f.id = s.id",
    ] {
        let out = f.db.agent_query(call_of(&c, q, AgentLimits::default())).await.unwrap();
        assert!(out.error.is_none(), "unexpected error for {q}: {:?}", out.error);
        if let Some(row) = out.rows.first() {
            assert!(all_redacted(row), "plan check must redact every column for: {q} (got {row:?})");
        }
    }

    // Materialized view columns have relkind 'm' (redacted by per-column check).
    let mv = f.db.agent_query(call_of(&c, "SELECT id, secret FROM fugue_ag.mv_users ORDER BY id", AgentLimits::default())).await.unwrap();
    assert!(all_redacted(&mv.rows[0]), "matview rows must be redacted: {:?}", mv.rows);

    // Join of two non-sensitive tables still shows values.
    let safe_join =
        f.db.agent_query(call_of(
            &c,
            "SELECT a.id, a.label, b.note FROM fugue_ag.safe_a a JOIN fugue_ag.safe_b b ON a.id = b.id",
            AgentLimits::default(),
        ))
        .await
        .unwrap();
    assert_eq!(safe_join.rows[0][1].as_deref(), Some("alpha"));
    assert_eq!(safe_join.rows[0][2].as_deref(), Some("beta"));

    // Plain single-table SELECT still shows non-sensitive columns.
    let single = f.db.agent_query(call_of(&c, "SELECT id, name FROM fugue_ag.users ORDER BY id", AgentLimits::default())).await.unwrap();
    assert_eq!((single.rows[0][0].as_deref(), single.rows[0][1].as_deref()), (Some("1"), Some("alice")));

    // Child with two parents (c INHERITS (a, b)), pattern on b.ssn, SELECT ssn FROM a must redact.
    let multi_inh = f.db.agent_query(call_of(&c, "SELECT ssn FROM fugue_ag.inh_a", AgentLimits::default())).await.unwrap();
    assert!(multi_inh.rows[0][0].as_deref().is_some_and(|s| s.starts_with("«redacted:")), "{:?}", multi_inh.rows);

    // Round 2 item 4: harmless table with 100 and 256 partitions shows values; 257 is redacted with note.
    make_partitions(f, admin_sid, 0, 100).await;
    exec_ok(f, admin_sid, "INSERT INTO fugue_ag.hp VALUES (1, 'ok-100');").await;
    let p100 = f.db.agent_query(call_of(&c, "SELECT id, label FROM fugue_ag.hp", AgentLimits::default())).await.unwrap();
    assert_eq!(p100.rows[0][1].as_deref(), Some("ok-100"), "100 partitions must show values: {p100:?}");

    make_partitions(f, admin_sid, 100, 256).await;
    let p256 = f.db.agent_query(call_of(&c, "SELECT id, label FROM fugue_ag.hp", AgentLimits::default())).await.unwrap();
    assert_eq!(p256.rows[0][1].as_deref(), Some("ok-100"), "256 partitions must show values: {p256:?}");

    make_partitions(f, admin_sid, 256, 257).await;
    let p257 = f.db.agent_query(call_of(&c, "SELECT id, label FROM fugue_ag.hp", AgentLimits::default())).await.unwrap();
    assert!(all_redacted(&p257.rows[0]), "257 partitions must redact: {:?}", p257.rows);
    assert!(p257.note.as_deref().is_some_and(|n| n.contains("256")), "257 partitions must carry note: {:?}", p257.note);

    // Post-cap division by zero does not discard already-read rows.
    let no_pat = f.save(pg_draft("cap-div0", port, "postgres", "dev", vec![]), pw).await.unwrap();
    let lim = AgentLimits { rows: 5, ..AgentLimits::default() };
    let res = f.db.agent_query(call_of(&no_pat, "SELECT g, 1 / (40 - g) FROM generate_series(1, 50) g", lim)).await.unwrap();
    assert!(res.error.is_none() && res.rows.len() == 5 && res.truncated);
}
