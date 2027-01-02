//! CI test cases for `agent_fake_pg`.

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
    // Modest role: old record has no pattern (would show "v1"), updated record adds a pattern
    // on dev (must redact using the lease's record, not fail on role check).
    let srv = start_fake(FakeCfg { role_powerful: false, col_source: (100, 1), ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let old = f.save(conn_draft("stale-pat", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let mut updated = draft_of(&old);
    updated.settings.sensitive_columns = vec!["public.users.email".to_owned()];
    let _new = f.db.save(crate::SaveInput { draft: updated, ..Default::default() }).await.unwrap();
    let res =
        f.db.agent_query(call_of(&old, "SELECT id FROM users", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(res.rows[0][0].as_deref(), Some("«redacted:secret_col»"), "patterns must come from lease record");

    // Role check also uses the lease's updated label (dev -> prod with powerful role).
    let srv_su = start_fake(FakeCfg { role_powerful: true, ..FakeCfg::default() }).await;
    let old_su = f.save(conn_draft("stale-lbl", srv_su.addr.port(), "dev", vec![]), "").await.unwrap();
    let mut upd_su = draft_of(&old_su);
    upd_su.settings.env_label = "prod".to_owned();
    let _new_su = f.db.save(crate::SaveInput { draft: upd_su, ..Default::default() }).await.unwrap();
    let err = f.db.agent_query(call_of(&old_su, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused);
}

#[tokio::test]
async fn stalls_cancel_on_lock_lease_save_deadline_and_slot_limit_8() {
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
    // Item 9a: call refused before statement is sent records no history entry.
    assert!(f.db.list_history(&c.id, super::WS, "", 10).await.unwrap().is_empty(), "unsent call must not record history");

    // Item 5: saving a connection cancels its running statement via lease.cancelled() and sends CancelRequest.
    let save_started = Arc::new(Notify::new());
    let srv_s = start_fake(FakeCfg { stall: StallAt::Stmt, started: Arc::clone(&save_started), ..FakeCfg::default() }).await;
    let cs = f.save(conn_draft("lease-save", srv_s.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, cs2) = (Arc::clone(&f.db), cs.clone());
    let hs =
        tokio::spawn(
            async move { db.agent_query(call_of(&cs2, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await },
        );
    save_started.notified().await;
    let mut upd = draft_of(&cs);
    upd.settings.comment = "updated".to_owned();
    f.db.save(crate::SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), hs).await.unwrap().unwrap().unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused);
    assert!(err.message().contains("connection changed"), "expected connection-changed message, got: {}", err.message());
    assert!(srv_s.obs.lock().unwrap().cancels >= 1, "save must trigger CancelRequest on running statement");

    // Part 0.5: query cancelled during plan check records no history entry.
    let exp_started = Arc::new(Notify::new());
    let srv_exp = start_fake(FakeCfg { stall: StallAt::Explain, started: Arc::clone(&exp_started), ..FakeCfg::default() }).await;
    let c_exp = f.save(conn_draft("exp-stall", srv_exp.addr.port(), "dev", vec!["public.users.email"]), "").await.unwrap();
    let tok_exp = CancellationToken::new();
    let (db, c_exp2, tok_exp2) = (Arc::clone(&f.db), c_exp.clone(), tok_exp.clone());
    let h_exp =
        tokio::spawn(async move { db.agent_query(call_of(&c_exp2, "SELECT id FROM users", AgentLimits::default(), tok_exp2, None)).await });
    exp_started.notified().await;
    tok_exp.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h_exp).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    assert!(f.db.list_history(&c_exp.id, super::WS, "", 10).await.unwrap().is_empty(), "plan-check cancel must not record history");

    // Host deadline (timeout + host_grace) fires, sends CancelRequest, and frees the slot.
    let dl_started = Arc::new(Notify::new());
    let srv_dl = start_fake(FakeCfg { stall: StallAt::Stmt, started: Arc::clone(&dl_started), ..FakeCfg::default() }).await;
    let c_dl = f.save(conn_draft("deadline", srv_dl.addr.port(), "dev", vec![]), "").await.unwrap();
    let short = AgentLimits { timeout: Duration::from_millis(50), host_grace: Duration::from_millis(100), ..AgentLimits::default() };
    let dl_err = f.db.agent_query(call_of(&c_dl, "SELECT 1", short, CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(dl_err.code(), Code::DatabaseTimeout);
    assert!(srv_dl.obs.lock().unwrap().cancels >= 1, "host deadline must send CancelRequest");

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
    let srv3 = start_fake(FakeCfg { stall: StallAt::Stmt, started: Arc::clone(&st_started), ..FakeCfg::default() }).await;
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
    assert_eq!(
        f2.db.agent_query(call_of(&c3, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err().code(),
        Code::Unavailable
    );
    for t in toks {
        t.cancel();
    }
    for h in handles {
        let _ = tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap();
    }
    assert!(srv3.obs.lock().unwrap().cancels >= 1, "cancel must send CancelRequest");
}

#[tokio::test]
async fn cap_cancels_skips_close_keeps_rows_and_checks_plan_errors_notices_and_shape() {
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
    assert!(srv.obs.lock().unwrap().cancels >= 1, "capped call must send CancelRequest");
    // Item 9a: sent query records exactly one history entry.
    assert_eq!(f.db.list_history(&c.id, super::WS, "", 10).await.unwrap().len(), 1);

    // Mask before 1 KiB cut: position secret so cutting before masking leaves "ERR_STR".
    let secret = "ERR_STRADDLE_SECRET_123456";
    let err_msg = format!("{}{secret}tail", "e".repeat(1017));
    let mask: AgentTextMask = Arc::new(move |s: &str| s.replace(secret, "[MASKED]").replace("COL_SECRET", "[COL]"));
    let srv_e = start_fake(FakeCfg { stmt_err: Some(err_msg), ..FakeCfg::default() }).await;
    let ce = f.save(conn_draft("err-mask", srv_e.addr.port(), "dev", vec![]), "").await.unwrap();
    let re =
        f.db.agent_query(call_of(&ce, "SELECT 1", AgentLimits::default(), CancellationToken::new(), Some(Arc::clone(&mask))))
            .await
            .unwrap();
    let em = re.error.unwrap().message;
    assert!(!em.contains("ERR_") && em.contains("[MASK"), "expected masked prefix before 1 KiB cut: {}", &em[1010..]);

    // Truncated (>2 KiB) error and (>1 KiB) notice are withheld.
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

    // Plan check CI test: valid non-sensitive source row for (10, 1) so ONLY the plan check can redact.
    let valid_source_row = vec![
        Some("10".to_owned()),
        Some("1".to_owned()),
        Some("public".to_owned()),
        Some("users".to_owned()),
        Some("id".to_owned()),
        Some("r".to_owned()),
        Some("{}".to_owned()),
        Some("{}".to_owned()),
        Some("f".to_owned()),
        Some("{}".to_owned()),
        Some("{}".to_owned()),
        Some("f".to_owned()),
    ];
    let plan_rows = vec![
        vec![
            Some("r".to_owned()),
            Some("1".to_owned()),
            Some("10".to_owned()),
            Some("f".to_owned()),
            Some("{}".to_owned()),
            None,
            None,
            None,
        ],
        vec![
            Some("m".to_owned()),
            Some("0".to_owned()),
            Some("10".to_owned()),
            Some("f".to_owned()),
            None,
            Some("public".to_owned()),
            Some("users".to_owned()),
            Some("{id,email}".to_owned()),
        ],
    ];
    let self_join_plan = r#"[{"Plan":{"Node Type":"Nested Loop","Plans":[{"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"},{"Node Type":"Seq Scan","Schema":"public","Relation Name":"users"}]}}]"#;
    let srv_p = start_fake(FakeCfg {
        col_name: "id".to_owned(),
        col_source: (10, 1),
        explain_json: Some(self_join_plan.to_owned()),
        plan_rels_rows: plan_rows.clone(),
        source_rows: vec![valid_source_row.clone()],
        jit_unsupported: true,
        ..FakeCfg::default()
    })
    .await;
    let cp = f.save(conn_draft("plan-ci", srv_p.addr.port(), "dev", vec!["public.users.email"]), "").await.unwrap();
    let rp = f.db.agent_query(call_of(&cp, "SELECT id FROM users", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(rp.rows[0][0].as_deref(), Some("«redacted:id»"));
    assert!(rp.note.is_some(), "plan-check redaction must include a note");
    assert!(srv_p.obs.lock().unwrap().jit_attempts >= 1 && srv_p.obs.lock().unwrap().jit_rollbacks >= 1, "jit=off fallback must succeed");

    // Part 0.1: unnameable scan (Custom Scan) with valid non-sensitive source row must still redact with a note.
    let custom_plan = r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ext"}}]"#;
    let srv_u = start_fake(FakeCfg {
        col_name: "id".to_owned(),
        col_source: (10, 1),
        explain_json: Some(custom_plan.to_owned()),
        plan_rels_rows: plan_rows,
        source_rows: vec![valid_source_row],
        ..FakeCfg::default()
    })
    .await;
    let cu = f.save(conn_draft("plan-unnameable", srv_u.addr.port(), "dev", vec!["public.users.email"]), "").await.unwrap();
    let ru = f.db.agent_query(call_of(&cu, "SELECT id FROM users", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(ru.rows[0][0].as_deref(), Some("«redacted:id»"));
    assert!(ru.note.as_deref().unwrap_or("").contains("cannot be named"), "{:?}", ru.note);

    // Item 3: malformed pattern adds a fixed note without echoing the pattern.
    let c_bad_pat = f.save(conn_draft("bad-pat", srv_p.addr.port(), "dev", vec!["users.email"]), "").await.unwrap();
    let rbp =
        f.db.agent_query(call_of(&c_bad_pat, "SELECT id FROM users", AgentLimits::default(), CancellationToken::new(), None))
            .await
            .unwrap();
    let note = rbp.note.unwrap_or_default();
    assert!(note.contains("schema.table.column") && !note.contains("users.email"), "{note}");

    // Item 8: single row over 1 MiB (20 cells x 60 KiB) returns zero rows, truncated = true, and a note.
    let srv_ov = start_fake(FakeCfg { col_count: 20, rows: vec![vec![Some("z".repeat(60_000)); 20]], ..FakeCfg::default() }).await;
    let cov = f.save(conn_draft("over-1m", srv_ov.addr.port(), "dev", vec![]), "").await.unwrap();
    let rov = f.db.agent_query(call_of(&cov, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert!(rov.rows.is_empty() && rov.truncated && rov.note.is_some(), "{rov:?}");

    // Masked column name, cell-count mismatch, and wide single row fitted.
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
