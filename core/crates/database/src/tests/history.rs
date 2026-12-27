//! What an entry holds, the list and the retention.

use std::time::Duration;

use fugue_platform::clock::Clock;

use super::{draft, Fixture, CANARY};
use crate::{Connection, Run, HISTORY_MAX_AGE, HISTORY_MAX_ENTRIES, MAX_HISTORY_SQL_BYTES};

pub(super) fn ran<'a>(sql: &'a str, f: &Fixture) -> Run<'a> {
    Run { sql, started_at: f.clock.now(), duration: Duration::from_micros(12_900), rows: 3, error_code: "", by_agent: false }
}

async fn connection(f: &Fixture) -> Connection {
    f.save(draft("shop"), "").await.unwrap()
}

async fn texts(f: &Fixture, c: &Connection, search: &str, limit: usize) -> Vec<String> {
    f.db.list_history(&c.id, "", search, limit).await.unwrap().into_iter().map(|e| e.sql).collect()
}

async fn entries(f: &Fixture) -> i64 {
    f.number("SELECT COUNT(*) FROM database_history").await
}

#[tokio::test]
async fn a_statement_is_sealed_without_its_secrets() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    for sql in [
        format!("ALTER ROLE app PASSWORD '{CANARY}'"),
        format!("SELECT '{token}'"),
        format!("SELECT 'postgres://u:{CANARY}@h/db'"),
        format!("ALTER ROLE app PASSWORD '{CANARY}"),
    ] {
        f.db.record(&c, ran(&sql, &f)).await;
        f.clock.advance(Duration::from_millis(1));
    }
    let listed = f.db.list_history(&c.id, "", "", 0).await.unwrap();
    assert_eq!(listed.len(), 4);
    for entry in &listed {
        assert!(entry.redacted && !entry.sql.contains("canary") && !entry.sql.contains("ghp_"), "{}", entry.sql);
    }
    let holds = "SELECT COUNT(*) FROM database_history WHERE instr(CAST(sealed_body AS TEXT), 'ALTER') > 0";
    assert_eq!(f.number(holds).await, 0);
    let first = &listed[3];
    assert_eq!((first.duration_ms, first.rows, first.source.as_str(), first.sql_truncated), (12, 3, "user", false));
}

#[tokio::test]
async fn a_long_statement_is_cut_between_characters() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    // The limit falls inside a two-byte character.
    let sql = format!("SELECT  '{}'", "é".repeat(MAX_HISTORY_SQL_BYTES));
    f.db.record(&c, Run { by_agent: true, error_code: "database.query_failed", ..ran(&sql, &f) }).await;
    let entry = f.db.list_history(&c.id, "", "", 0).await.unwrap().remove(0);
    assert!(entry.sql_truncated && !entry.redacted && sql.starts_with(&entry.sql));
    assert_eq!(entry.sql.len(), MAX_HISTORY_SQL_BYTES - 1);
    assert_eq!((entry.source.as_str(), entry.error_code.as_str()), ("agent", "database.query_failed"));
}

#[tokio::test]
async fn the_list_is_newest_first_searched_and_bounded() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    for sql in ["SELECT one", "SELECT Two", "DELETE FROM two", "SELECT three"] {
        f.db.record(&c, ran(sql, &f)).await;
        f.clock.advance(Duration::from_millis(1));
    }
    assert_eq!(texts(&f, &c, "", 2).await, ["SELECT three", "DELETE FROM two"]);
    assert_eq!(texts(&f, &c, "TWO", 0).await, ["DELETE FROM two", "SELECT Two"]);
    assert_eq!(texts(&f, &c, "two", 1).await, ["DELETE FROM two"]);
    assert_eq!(texts(&f, &c, "", 10_000).await.len(), 4);
    assert_eq!(f.db.clear_history(&c.id, "").await.unwrap(), 4);
    assert_eq!(entries(&f).await, 0);
}

#[tokio::test]
async fn entries_leave_by_age() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    f.db.record(&c, ran("SELECT old", &f)).await;
    f.clock.advance(HISTORY_MAX_AGE);
    f.db.record(&c, ran("SELECT new", &f)).await;
    assert_eq!(texts(&f, &c, "", 0).await, ["SELECT new", "SELECT old"]);
    f.clock.advance(Duration::from_millis(1));
    assert_eq!(texts(&f, &c, "", 0).await, ["SELECT new"]);
    f.clock.advance(HISTORY_MAX_AGE);
    // The sweep needs no vault.
    f.vault.lock();
    f.db.prune_history().await.unwrap();
    assert_eq!(entries(&f).await, 0);
}

#[tokio::test]
async fn a_connection_keeps_its_newest_entries_only() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    let other = f.save(draft("other"), "").await.unwrap();
    let now = f.number("SELECT created_at FROM database_connections LIMIT 1").await;
    for (id, count) in [(&c.id, HISTORY_MAX_ENTRIES + 3), (&other.id, 5)] {
        f.run(format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count}) \
             INSERT INTO database_history SELECT '{id}-' || printf('%06d', i), '{id}', {now} + i / 2, 'v1', x'00' FROM n;"
        ))
        .await;
    }
    f.db.prune_history().await.unwrap();
    assert_eq!(entries(&f).await, i64::from(HISTORY_MAX_ENTRIES) + 5);
    // The three oldest left; the other connection keeps its own.
    for (id, left) in [("000001", 0), ("000003", 0), ("000004", 1)] {
        assert_eq!(f.number(format!("SELECT COUNT(*) FROM database_history WHERE history_id = '{}-{id}'", c.id)).await, left, "{id}");
    }
}

// Two pages and one more: 401 entries written one at a time, some 3 s on the build server.
#[tokio::test]
async fn a_search_reads_past_its_first_page_and_past_a_damaged_entry() {
    let f = Fixture::new().await;
    let c = f.save(draft("shop"), "").await.unwrap();
    let at = |n: u64| f.clock_now() - std::time::Duration::from_secs(1000 - n);
    for n in 0..=(2 * crate::history::HISTORY_PAGE as u64) {
        let sql = if n == 0 { "SELECT 'needle'".to_owned() } else { format!("SELECT {n}") };
        let run = crate::Run { sql: &sql, started_at: at(n), duration: Duration::ZERO, rows: 0, error_code: "", by_agent: false };
        f.db.record(&c, run).await;
    }
    let found = f.db.list_history(&c.id, "", "needle", 0).await.unwrap();
    assert_eq!(found.len(), 1);
    f.run("UPDATE database_history SET sealed_body = x'00' WHERE started_at = (SELECT MAX(started_at) FROM database_history)".to_owned())
        .await;
    let found = f.db.list_history(&c.id, "", "", 3).await.unwrap();
    assert_eq!(found.iter().map(|entry| entry.sql.as_str()).collect::<Vec<_>>(), ["SELECT 399", "SELECT 398", "SELECT 397"]);
    assert_eq!(f.host.warnings.lock().unwrap().as_slice(), [("open database history", fugue_platform::errcode::Code::Internal)]);
}
