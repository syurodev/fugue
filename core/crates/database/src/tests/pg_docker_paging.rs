//! Real PostgreSQL 17 tests for part 3b paging, `FetchCell`, and transactions.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::Fixture;
use crate::session::SessionCmd;
use crate::{DbValueKind, RunInput};

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

pub(super) async fn run_paging_suite(f: &Fixture, s1: &str, s2: &str) {
    // 1. Exact has_more at 499, 500, 501, and 1000 rows (page_rows = 500).
    for (total, expect_more) in [(499usize, false), (500, false), (501, true), (1000, true)] {
        let sql = format!("SELECT generate_series(1, {total}) AS n");
        let out = f.db.run_query(run_in(s1, &sql, 500)).await.unwrap();
        assert_eq!(out.results[0].rows.len(), total.min(500), "total={total}");
        assert_eq!(out.results[0].has_more, expect_more, "total={total}");
        if expect_more {
            let p2 = f.db.fetch_page(s1, "", &out.query_id, 500).await.unwrap();
            assert_eq!(p2.rows.len(), total - 500, "total={total}");
            assert!(!p2.has_more, "total={total}");
        }
    }

    // 2. Cursor closed inside BEGIN keeps the transaction, then COMMIT is visible to s2.
    f.db.run_query(run_in(s1, "DROP TABLE IF EXISTS fugue_pg_tx; CREATE TABLE fugue_pg_tx (v int)", 0)).await.unwrap();
    f.db.run_query(run_in(s1, "BEGIN; INSERT INTO fugue_pg_tx VALUES (10)", 0)).await.unwrap();
    let cur = f.db.run_query(run_in(s1, "SELECT generate_series(1, 10)", 3)).await.unwrap();
    assert!(cur.results[0].has_more);
    // Closing via another query keeps tx open.
    f.db.run_query(run_in(s1, "SELECT 1", 0)).await.unwrap();
    let tx = f.db.transaction_state(s1, "").await.unwrap();
    assert!(tx.open && !tx.failed);
    let unseen = f.db.run_query(run_in(s2, "SELECT count(*) FROM fugue_pg_tx", 0)).await.unwrap();
    assert_eq!(unseen.results[0].rows[0][0].int_value, 0);
    let committed = f.db.commit(s1, "").await.unwrap();
    assert!(!committed.open && !committed.failed);
    let seen = f.db.run_query(run_in(s2, "SELECT count(*) FROM fugue_pg_tx", 0)).await.unwrap();
    assert_eq!(seen.results[0].rows[0][0].int_value, 1);

    // 3. DELETE ... RETURNING over one page is committed when the reply arrives.
    f.db.run_query(run_in(s1, "INSERT INTO fugue_pg_tx SELECT generate_series(1, 10)", 0)).await.unwrap();
    let del = f.db.run_query(run_in(s1, "DELETE FROM fugue_pg_tx RETURNING v", 3)).await.unwrap();
    assert!(!del.results[0].has_more && del.results[0].cut);
    let after_del = f.db.run_query(run_in(s2, "SELECT count(*) FROM fugue_pg_tx", 0)).await.unwrap();
    assert_eq!(after_del.results[0].rows[0][0].int_value, 0, "DELETE ... RETURNING must commit before reply");

    // 4. SELECT calling a writing function commits only the rows evaluated before cursor close.
    f.db.run_query(run_in(
        s1,
        "DROP TABLE IF EXISTS fugue_pg_fn_log; CREATE TABLE fugue_pg_fn_log (v int); \
         CREATE OR REPLACE FUNCTION fugue_pg_log(x int) RETURNS int LANGUAGE plpgsql AS \
         $$ BEGIN INSERT INTO fugue_pg_fn_log VALUES (x); RETURN x; END $$",
        0,
    ))
    .await
    .unwrap();
    let fn_cur = f.db.run_query(run_in(s1, "SELECT fugue_pg_log(g) FROM generate_series(1, 200) g", 2)).await.unwrap();
    assert!(fn_cur.results[0].has_more);
    // Running SELECT 1 closes the cursor without draining remaining rows.
    f.db.run_query(run_in(s1, "SELECT 1", 0)).await.unwrap();
    let logged = f.db.run_query(run_in(s2, "SELECT count(*) FROM fugue_pg_fn_log", 0)).await.unwrap();
    assert!(logged.results[0].rows[0][0].int_value > 0 && logged.results[0].rows[0][0].int_value < 200);

    // 5. CancelQuery during FetchPage.
    let slow_cur =
        f.db.run_query(run_in(s1, "SELECT pg_sleep(case when g > 2 then 30 else 0 end), g FROM generate_series(1, 5) g", 1)).await.unwrap();
    assert!(slow_cur.results[0].has_more);
    let (db_c, s1_c, qid) = (Arc::clone(&f.db), s1.to_owned(), slow_cur.query_id.clone());
    let fp = tokio::spawn(async move { db_c.fetch_page(&s1_c, "", &qid, 3).await });
    let poll_sql = "SELECT count(*) FROM pg_stat_activity WHERE query LIKE '%pg_sleep%' AND state = 'active' AND pid <> pg_backend_pid()";
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let active = f.db.run_query(run_in(s2, poll_sql, 0)).await.unwrap();
            if active.results[0].rows[0][0].int_value >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.db.cancel_query(s1, "").await.unwrap());
    let canceled = fp.await.unwrap().unwrap();
    assert_eq!(canceled.error.as_ref().unwrap().error_code, Code::Canceled);

    // 6. FetchCell of text and bytea over 1 MiB.
    let big = f.db.run_query(run_in(s1, "SELECT repeat('é', 600000), decode(repeat('ab', 600000), 'hex')", 0)).await.unwrap();
    let txt = f.db.fetch_cell(s1, "", &big.query_id, 0, 0, 0).await.unwrap();
    assert_eq!((txt.kind, txt.data.len(), txt.truncated), (DbValueKind::Text, 1_200_000, false));
    let bin = f.db.fetch_cell(s1, "", &big.query_id, 0, 0, 1).await.unwrap();
    assert_eq!((bin.kind, bin.data.len(), bin.data[0], bin.truncated), (DbValueKind::Binary, 600_000, 0xab, false));

    // 7. COMMIT failing on a deferred foreign key.
    f.db.run_query(run_in(
        s1,
        "DROP TABLE IF EXISTS fugue_fk_c; DROP TABLE IF EXISTS fugue_fk_p; \
         CREATE TABLE fugue_fk_p (id int PRIMARY KEY); \
         CREATE TABLE fugue_fk_c (pid int REFERENCES fugue_fk_p(id) DEFERRABLE INITIALLY DEFERRED)",
        0,
    ))
    .await
    .unwrap();
    f.db.run_query(run_in(s1, "BEGIN; INSERT INTO fugue_fk_c VALUES (999)", 0)).await.unwrap();
    let err = f.db.commit(s1, "").await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseQueryFailed);
    let after = f.db.transaction_state(s1, "").await.unwrap();
    assert!(!after.open && !after.failed);

    // 8. PR #780 item 1: deferred FK violation raised at implicit commit during cursor Close+Sync.
    f.db.run_query(run_in(
        s1,
        "CREATE OR REPLACE FUNCTION fugue_ins_bad_fk() RETURNS int LANGUAGE plpgsql AS \
         $$ BEGIN INSERT INTO fugue_fk_c VALUES (999); RETURN 999; END $$",
        0,
    ))
    .await
    .unwrap();
    let bad_ins = f.db.run_query(run_in(s1, "SELECT fugue_ins_bad_fk()", 10)).await.unwrap();
    let bad_err = bad_ins.results[0].error.as_ref().unwrap();
    assert_eq!((bad_err.error_code, bad_err.sql_state.as_str()), (Code::DatabaseQueryFailed, "23503"));

    // 9. PR #780 item 4: rows stay strictly ordered when crossing the 16 MiB page byte limit.
    let ord_sql = "SELECT g, CASE WHEN g % 2 = 1 THEN repeat('x', 70000) ELSE 'y' END FROM generate_series(1, 700) g ORDER BY g";
    let first = f.db.run_query(run_in(s1, ord_sql, 5000)).await.unwrap();
    let mut got: Vec<i64> = first.results[0].rows.iter().map(|r| r[0].int_value).collect();
    let mut more = first.results[0].has_more;
    while more {
        let next = f.db.fetch_page(s1, "", &first.query_id, 5000).await.unwrap();
        got.extend(next.rows.iter().map(|r| r[0].int_value));
        more = next.has_more;
    }
    assert_eq!(got, (1..=700i64).collect::<Vec<_>>());

    // 10. PR #780 item 7: 20 × 5 MB cells (> 64 MiB session quota) keep newest rows readable.
    let big_page = f.db.run_query(run_in(s1, "SELECT repeat('x', 5000000) FROM generate_series(1, 20)", 100)).await.unwrap();
    assert_eq!(big_page.results[0].rows.len(), 20);
    assert!(f.db.fetch_cell(s1, "", &big_page.query_id, 0, 19, 0).await.is_ok());
    assert_eq!(f.db.fetch_cell(s1, "", &big_page.query_id, 0, 0, 0).await.unwrap_err().code(), Code::DatabaseCursorExpired);

    // 11. PR #780 item 9: notices raised during page 1 of a multi-page cursor are returned on page 1.
    f.db.run_query(run_in(
        s1,
        "CREATE OR REPLACE FUNCTION fugue_emit_notice(x int) RETURNS int LANGUAGE plpgsql AS \
         $$ BEGIN IF x = 1 THEN RAISE NOTICE 'page1-notice'; END IF; RETURN x; END $$",
        0,
    ))
    .await
    .unwrap();
    let nres = f.db.run_query(run_in(s1, "SELECT fugue_emit_notice(g) FROM generate_series(1, 10) g", 2)).await.unwrap();
    assert!(nres.results[0].has_more);
    assert!(nres.results[0].notices.iter().any(|n| n.contains("page1-notice")));

    // 12. A FetchPage whose caller already left inside BEGIN consumes no row and keeps the cursor.
    f.db.run_query(run_in(s1, "BEGIN", 0)).await.unwrap();
    let kept = f.db.run_query(run_in(s1, "SELECT g FROM generate_series(1,100) g", 2)).await.unwrap();
    for departed_rows in [1, 2] {
        let caller_cancel = CancellationToken::new();
        caller_cancel.cancel();
        let (reply, done) = oneshot::channel();
        let cmd = SessionCmd::FetchPage { query_id: kept.query_id.clone(), page_rows: departed_rows, caller_cancel, reply };
        assert!(f.db.sessions.get_live(s1, f.clock_now()).unwrap().tx.send(cmd).is_ok());
        let _ = done.await.unwrap();
    }
    let next = f.db.fetch_page(s1, "", &kept.query_id, 2).await.unwrap();
    assert_eq!(next.rows.iter().map(|r| r[0].int_value).collect::<Vec<_>>(), vec![3, 4]);
    let done = f.db.commit(s1, "").await.unwrap();
    assert!(!done.open && !done.running);

    f.db.run_query(run_in(
        s1,
        "DROP FUNCTION IF EXISTS fugue_emit_notice(int); DROP FUNCTION IF EXISTS fugue_ins_bad_fk(); \
         DROP TABLE IF EXISTS fugue_fk_c; DROP TABLE IF EXISTS fugue_fk_p; DROP TABLE IF EXISTS fugue_pg_fn_log; \
         DROP FUNCTION IF EXISTS fugue_pg_log(int); DROP TABLE IF EXISTS fugue_pg_tx",
        0,
    ))
    .await
    .unwrap();
}
