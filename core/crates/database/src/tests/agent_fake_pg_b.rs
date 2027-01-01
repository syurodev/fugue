//! CI fake-PG tests for FUG-731 part B: `agent_schema` (cache-hit role check, masking,
//! deadline/cancel/save) and `agent_test` (steps, no server_message/host, missing password,
//! role check, deadline/cancel/save).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::super::{draft_of, Fixture};
use super::{conn_draft, start_fake, FakeCfg, StallAt, WS};
use crate::agent::{AgentLimits, AgentSchemaData, AgentSchemaReq, AgentTextMask};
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
