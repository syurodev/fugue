//! Test cases for `agent_fake_pg`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::super::{draft_of, Fixture};
use super::{call_of, conn_draft, start_fake, FakeCfg, StallAt};
use crate::agent::{AgentLimits, AgentTextMask, AGENT_MAX_CONCURRENT};

#[tokio::test]
async fn stale_record_uses_lease_label_and_patterns() {
    let srv = start_fake(FakeCfg { role_powerful: true, ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let old = f.save(conn_draft("stale", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let mut updated = draft_of(&old);
    updated.settings.env_label = "prod".to_owned();
    updated.settings.sensitive_columns = vec!["public.users.email".to_owned()];
    let _new = f.db.save(crate::SaveInput { draft: updated, ..Default::default() }).await.unwrap();
    let err = f.db.agent_query(call_of(&old, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused);
}

#[tokio::test]
async fn stalls_cancel_on_lock_and_session_end_and_slot_limit_8() {
    let role_started = Arc::new(Notify::new());
    let srv = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&role_started), ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("r-stall", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let tok = CancellationToken::new();
    let (db, c2, tok2) = (Arc::clone(&f.db), c.clone(), tok.clone());
    let h = tokio::spawn(async move { db.agent_query(call_of(&c2, "SELECT 1", AgentLimits::default(), tok2, None)).await });
    role_started.notified().await;
    tok.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);

    let begin_started = Arc::new(Notify::new());
    let srv2 = start_fake(FakeCfg { stall: StallAt::Begin, started: Arc::clone(&begin_started), ..FakeCfg::default() }).await;
    let c_b = f.save(conn_draft("b-stall", srv2.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, cb2) = (Arc::clone(&f.db), c_b.clone());
    let hb =
        tokio::spawn(
            async move { db.agent_query(call_of(&cb2, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await },
        );
    begin_started.notified().await;
    f.vault.lock();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), hb).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);

    let f2 = Fixture::new().await;
    let st_started = Arc::new(Notify::new());
    let st_release = Arc::new(Notify::new());
    let srv3 = start_fake(FakeCfg {
        stall: StallAt::Stmt,
        started: Arc::clone(&st_started),
        release: Arc::clone(&st_release),
        ..FakeCfg::default()
    })
    .await;
    let c3 = f2.save(conn_draft("slots", srv3.addr.port(), "dev", vec![]), "").await.unwrap();
    let mut handles = Vec::new();
    let mut toks = Vec::new();
    for _ in 0..AGENT_MAX_CONCURRENT {
        let t = CancellationToken::new();
        let (db, cc, tt) = (Arc::clone(&f2.db), c3.clone(), t.clone());
        let w = st_started.notified();
        tokio::pin!(w);
        w.as_mut().enable();
        handles.push(tokio::spawn(async move { db.agent_query(call_of(&cc, "SELECT 1", AgentLimits::default(), tt, None)).await }));
        w.await;
        toks.push(t);
    }
    let ninth = f2.db.agent_query(call_of(&c3, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(ninth.code(), Code::Unavailable);
    for t in toks {
        t.cancel();
    }
    for h in handles {
        let _ = tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap();
    }
    assert!(srv3.obs.lock().unwrap().cancels >= 1, "cancel must send CancelRequest");
}

#[tokio::test]
async fn cap_cancels_skips_close_keeps_rows_and_checks_errors_notices_and_shape() {
    let f = Fixture::new().await;
    let rows: Vec<Vec<Option<String>>> = (0..5).map(|i| vec![Some(format!("row-{i}"))]).collect();
    let srv = start_fake(FakeCfg { rows, error_after_row: Some(2), ..FakeCfg::default() }).await;
    let c = f.save(conn_draft("cap-err", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let lim = AgentLimits { rows: 2, ..AgentLimits::default() };
    let res = f.db.agent_query(call_of(&c, "SELECT x FROM t", lim, CancellationToken::new(), None)).await.unwrap();
    assert!(res.error.is_none(), "post-cap error must be ignored: {:?}", res.error);
    assert_eq!(res.rows.len(), 2);
    assert!(res.truncated);
    assert_eq!(srv.obs.lock().unwrap().closes, 0, "capped call must not drain/close portal");

    let secret = "ERR_STRADDLE_SECRET_123456";
    let err_msg = format!("{}{secret}tail", "e".repeat(1015));
    let mask: AgentTextMask = Arc::new(move |s: &str| s.replace(secret, "[MASKED]").replace("COL_SECRET", "[COL]"));
    let srv_e = start_fake(FakeCfg { stmt_err: Some(err_msg), ..FakeCfg::default() }).await;
    let ce = f.save(conn_draft("err-mask", srv_e.addr.port(), "dev", vec![]), "").await.unwrap();
    let re =
        f.db.agent_query(call_of(&ce, "SELECT 1", AgentLimits::default(), CancellationToken::new(), Some(Arc::clone(&mask))))
            .await
            .unwrap();
    let em = re.error.unwrap().message;
    assert!(!em.contains("ERR_STRADDLE"), "error secret leaked before cut: {em}");

    let srv_t = start_fake(FakeCfg { stmt_err: Some("x".repeat(2500)), ..FakeCfg::default() }).await;
    let ct = f.save(conn_draft("err-long", srv_t.addr.port(), "dev", vec![]), "").await.unwrap();
    let rt =
        f.db.agent_query(call_of(&ct, "SELECT 1", AgentLimits::default(), CancellationToken::new(), Some(Arc::clone(&mask))))
            .await
            .unwrap();
    assert!(rt.error.unwrap().message.contains("withheld"));

    let srv_n = start_fake(FakeCfg { stmt_notice: Some("n".repeat(1200)), ..FakeCfg::default() }).await;
    let cn = f.save(conn_draft("not-long", srv_n.addr.port(), "dev", vec![]), "").await.unwrap();
    let rn =
        f.db.agent_query(call_of(&cn, "SELECT 1", AgentLimits::default(), CancellationToken::new(), Some(Arc::clone(&mask))))
            .await
            .unwrap();
    assert!(rn.notices[0].contains("withheld"));

    let srv_m = start_fake(FakeCfg { col_name: "COL_SECRET".to_owned(), ..FakeCfg::default() }).await;
    let cm = f.save(conn_draft("col-mask", srv_m.addr.port(), "dev", vec!["public.t.c"]), "").await.unwrap();
    let rm =
        f.db.agent_query(call_of(&cm, "SELECT 1", AgentLimits::default(), CancellationToken::new(), Some(Arc::clone(&mask))))
            .await
            .unwrap();
    assert_eq!(rm.rows[0][0].as_deref(), Some("«redacted:[COL]»"));

    let srv_bad = start_fake(FakeCfg { rows: vec![vec![Some("a".to_owned()), Some("b".to_owned())]], ..FakeCfg::default() }).await;
    let cb = f.save(conn_draft("bad-shape", srv_bad.addr.port(), "dev", vec![]), "").await.unwrap();
    let rb = f.db.agent_query(call_of(&cb, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(rb.error.unwrap().code, Code::DatabaseUnreachable);

    let srv_w = start_fake(FakeCfg { rows: vec![vec![Some("w".repeat(1000))]], ..FakeCfg::default() }).await;
    let cw = f.save(conn_draft("wide-row", srv_w.addr.port(), "dev", vec![]), "").await.unwrap();
    let lim_w = AgentLimits { bytes: 200, ..AgentLimits::default() };
    let rw = f.db.agent_query(call_of(&cw, "SELECT 1", lim_w, CancellationToken::new(), None)).await.unwrap();
    assert!(rw.truncated && rw.rows.len() == 1 && rw.rows[0][0].as_deref().unwrap().len() < 200);
}
