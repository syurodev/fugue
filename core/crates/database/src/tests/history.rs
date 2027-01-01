//! What an entry holds, the list and the retention.

use std::time::Duration;

use fugue_platform::clock::Clock;

use super::{draft, Fixture, CANARY};
use crate::{Connection, Run, HISTORY_MAX_AGE, HISTORY_MAX_ENTRIES, MAX_HISTORY_SQL_BYTES};

pub(super) fn ran<'a>(sql: &'a str, f: &Fixture) -> Run<'a> {
    Run {
        sql,
        started_at: f.clock.now(),
        duration: Duration::from_micros(12_900),
        rows: 3,
        error_code: "",
        by_agent: false,
        session_id: "",
    }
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
        let run =
            crate::Run { sql: &sql, started_at: at(n), duration: Duration::ZERO, rows: 0, error_code: "", by_agent: false, session_id: "" };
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

#[tokio::test]
async fn session_id_separates_own_from_legacy_and_pages_past_500_others() {
    let f = Fixture::new().await;
    let c = connection(&f).await;
    // Empty session_id is rejected so legacy/user entries never match own.
    assert_eq!(f.db.list_history_own(&c.id, "", "", "", 10).await.err().unwrap().code(), fugue_platform::errcode::Code::InvalidArgument);

    // One older entry from "sess-own", followed by a legacy entry (no session_id) and 501 from "sess-other".
    let at = |n: u64| f.clock_now() - Duration::from_secs(1000 - n);
    let own_run = crate::Run {
        sql: "SELECT 'mine'",
        started_at: at(0),
        duration: Duration::ZERO,
        rows: 1,
        error_code: "",
        by_agent: true,
        session_id: "sess-own",
    };
    f.db.record(&c, own_run).await;

    let legacy_run = crate::Run {
        sql: "SELECT 'legacy'",
        started_at: at(1),
        duration: Duration::ZERO,
        rows: 1,
        error_code: "",
        by_agent: false,
        session_id: "",
    };
    f.db.record(&c, legacy_run).await;

    // Seal 501 other-session entries directly on SQLite for speed.
    let other_body = serde_json::json!({
        "sql": "SELECT 'other'",
        "duration_ms": 0,
        "rows": 1,
        "source": "agent",
        "session_id": "sess-other",
    });
    let plain = serde_json::to_vec(&other_body).unwrap();
    let rt = format!("database_history:{}:{}", c.id.len(), c.id);
    let mut rows = Vec::with_capacity(501);
    for i in 2..=502u64 {
        let id = format!("h-other-{i:04}");
        let binding = fugue_vault::RecordBinding { record_type: &rt, record_id: &id, key_id: "v1" };
        let sealed = f.vault.seal_record(binding, &plain).unwrap();
        let ms = crate::time::millis(at(i));
        rows.push((id, ms, sealed));
    }
    let cid = c.id.clone();
    f.db.db(move |sqlite| {
        let tx = sqlite.transaction().unwrap();
        {
            let mut stmt = tx
                .prepare("INSERT INTO database_history (history_id, connection_id, started_at, key_id, sealed_body) VALUES (?1, ?2, ?3, 'v1', ?4)")
                .unwrap();
            for (id, ms, sealed) in rows {
                stmt.execute(fugue_storage::rusqlite::params![id, cid, ms, sealed]).unwrap();
            }
        }
        tx.commit().unwrap();
        Ok(())
    })
    .await
    .unwrap();

    // Filtering while paging finds "sess-own" even behind >500 newer entries from "sess-other".
    let own = f.db.list_history_own(&c.id, "", "sess-own", "", 10).await.unwrap();
    assert_eq!(own.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(), ["SELECT 'mine'"]);
    assert_eq!(own[0].session_id, "sess-own");

    // Legacy entry loads with empty session_id and appears in all, never in own.
    let all = f.db.list_history(&c.id, "", "legacy", 10).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].session_id, "");
    assert!(f.db.list_history_own(&c.id, "", "sess-own", "legacy", 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn agent_history_searches_shown_text_withholds_wrong_engine_and_stops_on_cancel() {
    let f = Fixture::new().await;
    let mut d = draft("sens-hist");
    d.settings.sensitive_columns = vec!["public.users.pin".to_owned()];
    let c = f.save(d, "").await.unwrap();
    let at = f.clock_now();
    // Another session's Postgres entry (literal & double-quoted token in failed statement).
    let failed = crate::Run {
        sql: "SELECT \"badcol\" FROM users WHERE email = 'hidden@ex.com' AND pin = 4321",
        started_at: at,
        duration: Duration::ZERO,
        rows: 0,
        error_code: "database.query_failed",
        by_agent: true,
        session_id: "sess-other",
    };
    f.db.record(&c, failed).await;
    // Legacy/mismatched engine entry sealed directly with engine = "mysql".
    let mysql_body = serde_json::json!({
        "sql": "SELECT secret_mysql FROM users",
        "duration_ms": 0,
        "rows": 1,
        "source": "user",
        "engine": "mysql",
    });
    let rt = format!("database_history:{}:{}", c.id.len(), c.id);
    let binding = fugue_vault::RecordBinding { record_type: &rt, record_id: "h-mysql", key_id: "v1" };
    let sealed = f.vault.seal_record(binding, &serde_json::to_vec(&mysql_body).unwrap()).unwrap();
    let (cid, ms) = (c.id.clone(), crate::time::millis(at + Duration::from_secs(1)));
    f.db.db(move |sqlite| {
        sqlite
            .execute(
                "INSERT INTO database_history (history_id, connection_id, started_at, key_id, sealed_body) VALUES ('h-mysql', ?1, ?2, 'v1', ?3)",
                fugue_storage::rusqlite::params![cid, ms, sealed],
            )
            .unwrap();
        Ok(())
    })
    .await
    .unwrap();

    let req = |search: &'static str, cancel: tokio_util::sync::CancellationToken| crate::AgentHistoryReq {
        connection_id: &c.id,
        workspace_id: "",
        caller_session_id: "sess-me",
        scope_all: true,
        has_sensitive_patterns: true,
        search,
        limit: 10,
        mask: None,
        cancel,
    };
    let live = tokio_util::sync::CancellationToken::new;
    // Searching hidden literal, number, or double-quoted token returns nothing.
    for hidden in ["hidden@ex.com", "4321", "badcol", "secret_mysql"] {
        assert!(f.db.list_history_agent(req(hidden, live())).await.err().is_none());
        let hits = f.db.list_history_agent(req(hidden, live())).await.unwrap();
        assert!(hits.is_empty(), "search for hidden {hidden} must return 0 entries");
    }
    // Searching visible keyword finds the Postgres entry with literals and double-quotes replaced.
    let found = f.db.list_history_agent(req("users", live())).await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].redacted && !found[0].sql.contains("badcol") && !found[0].sql.contains("hidden@ex.com"));
    // Mismatched engine entry is withheld whole.
    let withheld = f.db.list_history_agent(req("engine mismatch", live())).await.unwrap();
    assert_eq!(withheld.len(), 1);
    assert!(withheld[0].redacted && withheld[0].sql.contains("withheld"));
    // Pre-cancelled token stops immediately.
    let cancelled = live();
    cancelled.cancel();
    assert_eq!(
        f.db.list_history_agent(req("", cancelled)).await.err().unwrap().code(),
        fugue_platform::errcode::Code::DatabaseAgentRefused
    );
}

#[tokio::test]
async fn agent_history_cancels_between_pages() {
    let f = Fixture::new().await;
    let c = f.save(draft("pg-cancel-pages"), "").await.unwrap();
    let at = f.clock_now();
    // Write HISTORY_PAGE + 5 entries with a non-matching search so paging must advance to page 2.
    for i in 0..(crate::history::HISTORY_PAGE + 5) {
        f.db.record(
            &c,
            crate::Run {
                sql: &format!("SELECT {i}"),
                started_at: at + Duration::from_millis(u64::try_from(i).unwrap()),
                duration: Duration::ZERO,
                rows: 1,
                error_code: "",
                by_agent: false,
                session_id: "sess-a",
            },
        )
        .await;
    }
    let tok = tokio_util::sync::CancellationToken::new();
    let tok_cb = tok.clone();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_cb = std::sync::Arc::clone(&calls);
    let mask: crate::AgentTextMask = std::sync::Arc::new(move |s: &str| {
        calls_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tok_cb.cancel();
        s.to_owned()
    });
    let err =
        f.db.list_history_agent(crate::AgentHistoryReq {
            connection_id: &c.id,
            workspace_id: "",
            caller_session_id: "sess-b",
            scope_all: true,
            has_sensitive_patterns: false,
            search: "never_matches_anything",
            limit: 10,
            mask: Some(mask),
            cancel: tok,
        })
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), fugue_platform::errcode::Code::DatabaseAgentRefused);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), crate::history::HISTORY_PAGE);
}
