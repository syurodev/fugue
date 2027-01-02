//! Second-round CI fake-PG tests for PR #796:
//! - MUST 1: `agent_test` peeks `SaveMode::Never` passwords and uses open pool's password.
//! - MUST 3: `agent_schema`/`agent_role_check` cancel & timeout on hanging accept and `current_database()`.
//! - SHOULD 6: save mid-catalog-read sends `CancelRequest` and reports connection changed.
//! - Missing coverage: host masking of DDL & defaults, withholding of cut defaults, literal
//!   replacement in schema output (without Docker), vault lock on schema/role-check/test, and
//!   untrusted server refusal in `agent_test`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::super::{draft_of, Fixture};
use super::wire::TableFixture;
use super::{call_of, conn_draft, start_fake, FakeCfg, StallAt, WS};
use crate::agent::{AgentLimits, AgentSchemaData, AgentSchemaReq, AgentTextMask};
use crate::{Auth, SaveInput, SaveMode, Secrets};

async fn start_accept_and_hang() -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    (port, task)
}

#[tokio::test]
async fn agent_test_peeks_never_save_password_and_falls_back_to_open_pool() {
    let srv = start_fake(FakeCfg { expect_md5: Some("one-time-pw".to_owned()), ..FakeCfg::default() }).await;
    let f = Fixture::new().await;
    let mut d = conn_draft("never-pw", srv.addr.port(), "dev", vec![]);
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::Never);
    let c = f.save(d, "").await.unwrap();

    f.db.provide_secret(&c.id, WS, Secrets { password: Secret::new(b"one-time-pw".to_vec()), ..Secrets::default() }, None).await.unwrap();

    // Test succeeds WITHOUT consuming the one-time password.
    let t1 = f.db.agent_test(&c.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(t1.ok, "{:?}", t1.steps);

    // Subsequent agent_query still receives the unconsumed one-time password, opens the pool, and
    // removes the one-time password from memory.
    let q = f.db.agent_query(call_of(&c, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(q.rows.len(), 1);

    // No second provide_secret: agent_test MUST fall back to the live open pool's password.
    assert!(
        f.db.pools.open_secret(&c, crate::memory::Slot::Password).is_some(),
        "live pool must expose its password for matching endpoint"
    );
    let mut wrong_ep = c.clone();
    wrong_ep.port = srv.addr.port().wrapping_add(1).max(1);
    assert!(f.db.pools.open_secret(&wrong_ep, crate::memory::Slot::Password).is_none(), "open_secret must refuse a mismatched endpoint");
    let t2 = f.db.agent_test(&c.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(t2.ok, "agent_test with open pool must use pool password: {:?}", t2.steps);

    // Changing the endpoint must NOT hand the old pool's password to the new endpoint.
    let mut moved = draft_of(&c);
    moved.port = u32::from(srv.addr.port().wrapping_add(1).max(1));
    f.db.save(SaveInput { draft: moved, ..Default::default() }).await.unwrap();
    let t3 = f.db.agent_test(&c.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(!t3.ok && t3.steps[0].error_code == Some(Code::DatabasePasswordRequired), "{:?}", t3.steps);

    // Item 1: shutting down with a live pool must not deadlock on Weak<PoolHandle> cleanup.
    let srv_close = start_fake(FakeCfg::default()).await;
    let cc = f.save(conn_draft("live-close", srv_close.addr.port(), "dev", vec![]), "").await.unwrap();
    let lease = f.db.acquire(&cc.id, WS).await.unwrap();
    drop(lease);
    assert!(tokio::time::timeout(Duration::from_secs(5), f.db.close()).await.is_ok(), "shutdown with live pool deadlocked");
}

#[tokio::test]
async fn agent_schema_and_role_check_honor_deadline_and_cancel_on_hang_and_current_db() {
    let (hang_port, hang_task) = start_accept_and_hang().await;
    let f = Fixture::new().await;
    let ch = f.save(conn_draft("hang-conn", hang_port, "dev", vec![]), "").await.unwrap();
    let short = AgentLimits { timeout: Duration::from_millis(60), host_grace: Duration::from_millis(60), ..AgentLimits::default() };

    let s_to =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &ch.id,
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
    assert_eq!(s_to.unwrap_err().code(), Code::DatabaseTimeout);

    let r_to = f.db.agent_role_check(&ch.id, WS, short, CancellationToken::new()).await;
    assert_eq!(r_to.unwrap_err().code(), Code::DatabaseTimeout);

    // Immediate caller cancel frees the slot even while acquire hangs.
    let tok = CancellationToken::new();
    let (db, ch2, tok2) = (Arc::clone(&f.db), ch.clone(), tok.clone());
    let h = tokio::spawn(async move { db.agent_role_check(&ch2.id, WS, AgentLimits::default(), tok2).await });
    tok.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    hang_task.abort();

    // Stalled current_database() on an empty-database connection cancels and sends CancelRequest.
    let started = Arc::new(Notify::new());
    let srv_cd = start_fake(FakeCfg { stall: StallAt::CurrentDb, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let mut cd = conn_draft("currdb-stall", srv_cd.addr.port(), "dev", vec![]);
    cd.settings.database.clear();
    let c_cd = f.save(cd, "").await.unwrap();
    let tok_cd = CancellationToken::new();
    let (db, c_cd2, tok_cd2) = (Arc::clone(&f.db), c_cd.clone(), tok_cd.clone());
    let h_cd = tokio::spawn(async move {
        db.agent_schema(AgentSchemaReq {
            conn_id: &c_cd2.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: tok_cd2,
        })
        .await
    });
    started.notified().await;
    tok_cd.cancel();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h_cd).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    assert!(srv_cd.obs.lock().unwrap().cancels >= 1, "stalled current_database() must receive CancelRequest");
}

#[tokio::test]
async fn schema_save_sends_cancel_and_vault_lock_untrusted_and_ddl_masking() {
    let f = Fixture::new().await;

    // SHOULD 6: save mid-catalog-read sends CancelRequest and reports connection changed.
    let sv_started = Arc::new(Notify::new());
    let srv_sv = start_fake(FakeCfg { stall: StallAt::Catalog, started: Arc::clone(&sv_started), ..FakeCfg::default() }).await;
    let csv = f.save(conn_draft("cat-save", srv_sv.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, csv2) = (Arc::clone(&f.db), csv.clone());
    let h_sv = tokio::spawn(async move {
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
    sv_started.notified().await;
    let mut upd = draft_of(&csv);
    upd.settings.comment = "changed".to_owned();
    f.db.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let sv_err = tokio::time::timeout(Duration::from_secs(2), h_sv).await.unwrap().unwrap().unwrap_err();
    assert!(sv_err.message().contains("connection changed"), "{sv_err:?}");
    assert!(srv_sv.obs.lock().unwrap().cancels >= 1, "save during catalog read must send CancelRequest");

    // Vault lock cancels stalled schema catalog read (sends CancelRequest) and stalled agent_test.
    let lk_started = Arc::new(Notify::new());
    let srv_lk = start_fake(FakeCfg { stall: StallAt::Catalog, started: Arc::clone(&lk_started), ..FakeCfg::default() }).await;
    let clk = f.save(conn_draft("cat-lock", srv_lk.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, clk2) = (Arc::clone(&f.db), clk.clone());
    let h_lk = tokio::spawn(async move {
        db.agent_schema(AgentSchemaReq {
            conn_id: &clk2.id,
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
    lk_started.notified().await;
    f.vault.lock();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h_lk).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    assert!(srv_lk.obs.lock().unwrap().cancels >= 1, "vault lock during catalog read must send CancelRequest");
    f.vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();

    let tl_started = Arc::new(Notify::new());
    let srv_tl = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&tl_started), ..FakeCfg::default() }).await;
    let ctl = f.save(conn_draft("test-lock", srv_tl.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, ctl2) = (Arc::clone(&f.db), ctl.clone());
    let h_tl = tokio::spawn(async move { db.agent_test(&ctl2.id, WS, AgentLimits::default(), None, CancellationToken::new()).await });
    tl_started.notified().await;
    f.vault.lock();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h_tl).await.unwrap().unwrap().unwrap_err().code(), Code::DatabaseAgentRefused);
    f.vault.unlock(Secret::new(b"master-pw".to_vec())).await.unwrap();

    // Untrusted server (standard_conforming_strings=off) refused by agent_test.
    let srv_un = start_fake(FakeCfg { untrusted_scs: true, ..FakeCfg::default() }).await;
    let cun = f.save(conn_draft("test-untrusted", srv_un.addr.port(), "dev", vec![]), "").await.unwrap();
    let un_err = f.db.agent_test(&cun.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap_err();
    assert_eq!(un_err.code(), Code::DatabaseAgentRefused);

    // Host masking of DDL & defaults, literal replacement without Docker, and withholding of cut default.
    let mask: AgentTextMask = Arc::new(|s: &str| s.replace("CANARY_DEF_VAL", "[M]").replace("CANARY_VIEW_VAL", "[M]"));
    let tf = TableFixture {
        col_default: "'CANARY_DEF_VAL'::text".to_owned(),
        index_def: "CREATE INDEX idx_1 ON public.t (tag) WHERE tag = 'idx_lit'".to_owned(),
        index_col: "(tag || 'idx_col_lit')".to_owned(),
        view_def: "SELECT 'CANARY_VIEW_VAL'::text".to_owned(),
        is_view: false,
    };
    let srv_m = start_fake(FakeCfg { table_fixture: Some(tf), ..FakeCfg::default() }).await;
    let cm = f.save(conn_draft("schema-mask", srv_m.addr.port(), "dev", vec![]), "").await.unwrap();
    let mres =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &cm.id,
            workspace_id: WS,
            schema: Some("public"),
            table: Some("t"),
            ddl: true,
            refresh: false,
            limits: AgentLimits::default(),
            mask: Some(Arc::clone(&mask)),
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Table { description, ddl } = mres.data else { panic!("expected table") };
    assert!(!description.columns[0].default_expression.contains("CANARY_DEF_VAL"));
    assert!(!ddl.unwrap().text.contains("CANARY_DEF_VAL"));

    // Sensitive connection replaces literals in defaults, index columns/def, and DDL without Docker.
    let csens = f.save(conn_draft("schema-sens", srv_m.addr.port(), "dev", vec!["public.x.pin"]), "").await.unwrap();
    let sres =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &csens.id,
            workspace_id: WS,
            schema: Some("public"),
            table: Some("t"),
            ddl: true,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Table { description: sd, ddl: sddl } = sres.data else { panic!("expected table") };
    assert!(!sd.columns[0].default_expression.contains("CANARY_DEF_VAL"));
    assert!(!sd.indexes[0].columns[0].contains("idx_col_lit"));
    assert!(!sd.indexes[0].definition.contains("idx_lit"));
    assert!(!sddl.unwrap().text.contains("CANARY_DEF_VAL"));

    // Cut (>4096-byte) column default is withheld whole.
    let cut_def = format!("'{}CANARY_TAIL_99'", "a".repeat(4095));
    let tf_cut = TableFixture {
        col_default: cut_def,
        index_def: String::new(),
        index_col: "tag".to_owned(),
        view_def: String::new(),
        is_view: false,
    };
    let srv_cut = start_fake(FakeCfg { table_fixture: Some(tf_cut), ..FakeCfg::default() }).await;
    let ccut = f.save(conn_draft("schema-cut-def", srv_cut.addr.port(), "dev", vec![]), "").await.unwrap();
    let cres =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &ccut.id,
            workspace_id: WS,
            schema: Some("public"),
            table: Some("t"),
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Table { description: cd, .. } = cres.data else { panic!("expected table") };
    assert!(cd.columns[0].default_expression.contains("withheld: truncated before masking"), "{}", cd.columns[0].default_expression);
}

#[tokio::test]
async fn role_check_save_triggers_lease_watcher_cancel_request() {
    let f = Fixture::new().await;
    let started = Arc::new(Notify::new());
    let srv = start_fake(FakeCfg { stall: StallAt::Role, started: Arc::clone(&started), ..FakeCfg::default() }).await;
    let c = f.save(conn_draft("role-save", srv.addr.port(), "dev", vec![]), "").await.unwrap();
    let (db, c2) = (Arc::clone(&f.db), c.clone());
    let h = tokio::spawn(async move { db.agent_role_check(&c2.id, WS, AgentLimits::default(), CancellationToken::new()).await });
    started.notified().await;
    let mut upd = draft_of(&c);
    upd.settings.comment = "changed".to_owned();
    f.db.save(SaveInput { draft: upd, ..Default::default() }).await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(2), h).await.unwrap().unwrap().unwrap_err();
    assert!(err.message().contains("connection changed"), "{err:?}");
    assert!(srv.obs.lock().unwrap().cancels >= 1, "save during role check must send CancelRequest");
}
