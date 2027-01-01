//! CI fake-PG tests for FUG-731 part B: `agent_schema` (cache-hit role check, masking,
//! deadline/cancel/save) and `agent_test` (steps, no server_message/host, missing password,
//! role check, deadline/cancel/save).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::errcode::Code;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::super::{draft_of, Fixture};
use super::{call_of, conn_draft, start_fake, FakeCfg, StallAt, WS};
use crate::agent::{mask_agent_text, AgentLimits, AgentSchemaData, AgentSchemaReq, AgentTextMask};
use crate::{Auth, SaveInput};

#[tokio::test]
async fn agent_schema_checks_role_on_cache_hit_masks_and_cancels() {
    let powerful = Arc::new(AtomicBool::new(false));
    let srv = start_fake(FakeCfg { role_powerful_flag: Some(Arc::clone(&powerful)), ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("schema-prod", srv.addr.port(), "prod", vec![]), "").await.unwrap();
    let mask: AgentTextMask = Arc::new(|s: &str| s.replace("s3cr3t", "[MASKED]"));

    let first =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &c.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: Some(Arc::clone(&mask)),
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Schemas(list) = first.data else { panic!("expected schemas") };
    assert!(!list.schemas[0].comment.contains("s3cr3t"), "comment must be masked: {:?}", list.schemas[0].comment);

    // Promote role after cache is warm: cache hit MUST still run the role check and refuse.
    powerful.store(true, Ordering::SeqCst);
    let hit =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &c.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: Some(Arc::clone(&mask)),
            cancel: CancellationToken::new(),
        })
        .await;
    assert_eq!(hit.unwrap_err().code(), Code::DatabaseAgentRefused, "cache hit must still run role check");

    // Deadline, cancel, and save on stalled role check.
    let started = Arc::new(Notify::new());
    let srv_s = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let cs = f.save(conn_draft("schema-stall", srv_s.addr.port(), "dev", vec![]), "").await.unwrap();
    let short = AgentLimits { timeout: Duration::from_millis(50), host_grace: Duration::from_millis(80), ..AgentLimits::default() };
    let dl =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &cs.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: short,
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await;
    assert_eq!(dl.unwrap_err().code(), Code::DatabaseTimeout);

    let tok = CancellationToken::new();
    let (db, cs2, tok2) = (Arc::clone(&f.db), cs.clone(), tok.clone());
    let h = tokio::spawn(async move {
        db.agent_schema(AgentSchemaReq {
            conn_id: &cs2.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: tok2,
        })
        .await
    });
    started.notified().await;
    tok.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);

    // Saving connection mid-call reports connection changed.
    let save_started = Arc::new(Notify::new());
    let srv_sv = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&save_started), ..FakeCfg::default() }).await;
    let csv = f.save(conn_draft("schema-save", srv_sv.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, csv2) = (Arc::clone(&f.db), csv.clone());
    let hsv = tokio::spawn(async move {
        db.agent_schema(AgentSchemaReq {
            conn_id: &csv2.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
    });
    save_started.notified().await;
    let mut upd = draft_of(&csv);
    upd.settings.comment = "changed".to_owned();
    f.db.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), hsv).await.unwrap().unwrap().unwrap_err();
    assert!(err.message().contains("connection changed"), "{err:?}");
}

#[tokio::test]
async fn agent_test_checks_role_masks_version_fails_closed_without_password_and_cancels() {
    let ver_secret = "VER_STRADDLE_SECRET_999";
    let version = format!("{} {ver_secret} tail", "1".repeat(245));
    let mask: AgentTextMask = Arc::new(move |s: &str| s.replace(ver_secret, "[VER]"));
    let srv = start_fake(FakeCfg { role_powerful: true, server_version: version, ..FakeCfg::default() }).await;
    let f = Fixture::new().await;

    // On dev: ok with role_note, masked before 256-byte cut, no host/server_message in Debug.
    let dev = f.save(conn_draft("test-dev", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let res = f.db.agent_test(&dev.id, WS, AgentLimits::default(), Some(Arc::clone(&mask)), CancellationToken::new()).await.unwrap();
    assert!(res.ok && res.role_note.is_some());
    assert!(res.server_version.len() <= 256 && !res.server_version.contains("VER_") && res.server_version.contains("[VER"));
    let dbg = format!("{res:?}");
    assert!(!dbg.contains("127.0.0.1") && !dbg.contains("server_message") && !dbg.contains("[VER"), "{dbg}");

    // On prod: powerful role refused.
    let prod = f.save(conn_draft("test-prod", srv.addr.port(), "prod", vec![]), "").await.unwrap();
    let err = f.db.agent_test(&prod.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused);

    // Missing password fails closed on step auth (never prompts).
    let mut pw_d = conn_draft("test-nopw", srv.addr.port(), "dev", vec![]);
    pw_d.auth = Some(Auth::UserPassword);
    let nopw = f.save(pw_d, "").await.unwrap();
    let np = f.db.agent_test(&nopw.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(!np.ok && np.steps[0].name == "auth" && np.steps[0].error_code == Some(Code::DatabasePasswordRequired), "{np:?}");

    // Deadline and cancel.
    let started = Arc::new(Notify::new());
    let srv_s = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let cs = f.save(conn_draft("test-stall", srv_s.addr.port(), "dev", vec![]), "").await.unwrap();
    let short = AgentLimits { timeout: Duration::from_millis(50), host_grace: Duration::from_millis(80), ..AgentLimits::default() };
    assert_eq!(f.db.agent_test(&cs.id, WS, short, None, CancellationToken::new()).await.unwrap_err().code(), Code::DatabaseTimeout);

    let tok = CancellationToken::new();
    let (db, cs2, tok2) = (Arc::clone(&f.db), cs.clone(), tok.clone());
    let h = tokio::spawn(async move { db.agent_test(&cs2.id, WS, AgentLimits::default(), None, tok2).await });
    started.notified().await;
    tok.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
}

#[tokio::test]
async fn agent_test_reports_closed_port_refused_login_single_conn_save_cancel_and_hidden_version_secret() {
    let f = Fixture::new().await;

    // Item 1: closed port reports ok=false with tcp step failed (no bare error).
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = l.local_addr().unwrap().port();
    drop(l);
    let closed = f.save(conn_draft("test-closed", closed_port, "dev", vec![]), "").await.unwrap();
    let cr = f.db.agent_test(&closed.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(!cr.ok && cr.steps.iter().any(|s| s.name == "tcp" && s.status == "failed"), "{cr:?}");

    // Item 1: refused login reports ok=false with auth step failed.
    let srv_auth = start_fake(FakeCfg { auth_fail: true, ..FakeCfg::default() }).await;
    let auth_c = f.save(conn_draft("test-auth-fail", srv_auth.addr.port(), "dev", vec![]), "").await.unwrap();
    let ar = f.db.agent_test(&auth_c.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(!ar.ok && ar.steps.iter().any(|s| s.name == "auth" && s.status == "failed"), "{ar:?}");

    // Item 1: successful test opens exactly ONE connection (no pool warmup + second dial).
    // Item 12: zero-width bidi chars inside a secret in server_version are stripped before masking.
    let secret = "VER_BIDI_SECRET_77";
    let mask: AgentTextMask = Arc::new(move |s: &str| s.replace(secret, "[VER]"));
    let srv_ok = start_fake(FakeCfg { server_version: "17.2 VER_BIDI_\u{200B}SECRET_77".to_owned(), ..FakeCfg::default() }).await;
    let ok_c = f.save(conn_draft("test-once", srv_ok.addr.port(), "dev", vec![]), "").await.unwrap();
    let ok_r = f.db.agent_test(&ok_c.id, WS, AgentLimits::default(), Some(mask), CancellationToken::new()).await.unwrap();
    assert!(ok_r.ok, "{ok_r:?}");
    assert_eq!(srv_ok.obs.lock().unwrap().conns, 1, "agent_test must connect exactly once");
    assert!(!ok_r.server_version.contains("VER_BIDI") && ok_r.server_version.contains("[VER]"), "{}", ok_r.server_version);

    // Item 1: saving the connection mid-test cancels it with "connection changed".
    let save_started = Arc::new(Notify::new());
    let srv_sv = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&save_started), ..FakeCfg::default() }).await;
    let csv = f.save(conn_draft("test-save", srv_sv.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, csv2) = (Arc::clone(&f.db), csv.clone());
    let hsv = tokio::spawn(async move { db.agent_test(&csv2.id, WS, AgentLimits::default(), None, CancellationToken::new()).await });
    save_started.notified().await;
    let mut upd = draft_of(&csv);
    upd.settings.comment = "changed".to_owned();
    f.db.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), hsv).await.unwrap().unwrap().unwrap_err();
    assert!(err.message().contains("connection changed"), "{err:?}");
}

#[tokio::test]
async fn agent_schema_withholds_truncated_comments_cancels_catalog_and_masks_url_creds() {
    // Item 5: mask_agent_text catches URL credentials in comments/text.
    let masked = mask_agent_text("see postgres://admin:s3cr3t@db.local/app for details", None);
    assert!(!masked.contains("s3cr3t") && masked.contains("postgres://"), "{masked}");

    // Item 4: a 4,100-byte comment with a secret straddling byte 4096 is withheld, never cut before mask.
    let secret = "CMT_STRADDLE_SECRET_4096";
    let comment = format!("{}{secret}tail", "x".repeat(4085));
    let mask: AgentTextMask = Arc::new(move |s: &str| s.replace(secret, "[M]"));
    let srv = start_fake(FakeCfg { schema_comment: Some(comment), ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("schema-trunc", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let res =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &c.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: Some(mask),
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Schemas(list) = res.data else { panic!("expected schemas") };
    assert!(
        list.schemas[0].comment.contains("withheld: truncated before masking") && !list.schemas[0].comment.contains("CMT_STRADDLE"),
        "{:?}",
        list.schemas[0].comment
    );

    // Item 10: cancelled catalog read sends CancelRequest to the server.
    let started = Arc::new(Notify::new());
    let srv_c = start_fake(FakeCfg { stall: StallAt::Catalog, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let cc = f.save(conn_draft("schema-cat-cancel", srv_c.addr.port(), "dev", vec![]), "").await.unwrap();
    let tok = CancellationToken::new();
    let (db, cc2, tok2) = (Arc::clone(&f.db), cc.clone(), tok.clone());
    let h = tokio::spawn(async move {
        db.agent_schema(AgentSchemaReq {
            conn_id: &cc2.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: tok2,
        })
        .await
    });
    started.notified().await;
    tok.cancel();
    let err = tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err();
    assert_eq!(err.code(), Code::DatabaseAgentRefused);
    assert!(srv_c.obs.lock().unwrap().cancels >= 1, "cancelled schema read must send CancelRequest");
}

#[tokio::test]
async fn agent_role_check_cancel_lock_and_query_saves_session_id() {
    let f = Fixture::new().await;

    // agent_role_check respects caller cancel and vault lock.
    let started = Arc::new(Notify::new());
    let srv_r = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let cr = f.save(conn_draft("role-cancel", srv_r.addr.port(), "dev", vec![]), "").await.unwrap();
    let tok = CancellationToken::new();
    let (db, cr2, tok2) = (Arc::clone(&f.db), cr.clone(), tok.clone());
    let h = tokio::spawn(async move { db.agent_role_check(&cr2.id, WS, AgentLimits::default(), tok2).await });
    started.notified().await;
    tok.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);

    let started_l = Arc::new(Notify::new());
    let srv_l = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&started_l), ..FakeCfg::default() }).await;
    let cl = f.save(conn_draft("role-lock", srv_l.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, cl2) = (Arc::clone(&f.db), cl.clone());
    let hl = tokio::spawn(async move { db.agent_role_check(&cl2.id, WS, AgentLimits::default(), CancellationToken::new()).await });
    started_l.notified().await;
    f.vault.lock();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), hl).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    f.vault.unlock(fugue_platform::redact::Secret::new(b"master-pw".to_vec())).await.unwrap();

    // Successful fake-PG agent_query stores session_id in history.
    let srv_q = start_fake(FakeCfg::default()).await;
    let cq = f.save(conn_draft("query-sess", srv_q.addr.port(), "dev", vec![]), "").await.unwrap();
    let res = f.db.agent_query(call_of(&cq, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(res.rows.len(), 1);
    let own = f.db.list_history_own(&cq.id, WS, "sess-fake", "", 10).await.unwrap();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].session_id, "sess-fake");
    let _ = UNIX_EPOCH;
}
