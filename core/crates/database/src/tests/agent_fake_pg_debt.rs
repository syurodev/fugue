//! Non-ignored guard tests for FUG-731 agent-tool debt:
//! - Save committed before pools close causes `agent_query`, `agent_explain`, and `agent_schema`
//!   to reload the record and refuse with "connection changed".
//! - `peek_secret` refuses when the stored endpoint differs in either direction of `same_endpoint`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use tokio_util::sync::CancellationToken;

use super::super::{draft_of, Fixture};
use super::{call_of, conn_draft, start_fake, FakeCfg, WS};
use crate::agent::{AgentLimits, AgentSchemaReq};
use crate::memory::Slot;
use crate::{SaveInput, SaveMode, Secrets, SslChoice, SslMode};

#[tokio::test]
async fn save_between_commit_and_pool_close_refuses_query_explain_and_schema() {
    let srv = start_fake(FakeCfg::default()).await;
    let f = Fixture::new().await;
    let c = f.save(conn_draft("save-gap", srv.addr.port(), "dev", vec![]), "").await.unwrap();

    // Warm the pool so the old handle stays open while the save is held.
    let warm = f.db.agent_query(call_of(&c, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap();
    assert_eq!(warm.rows[0][0].as_deref(), Some("v1"));

    let (entered, release) = f.db.hold_save_before_pool_close(&c.id);
    let mut upd = draft_of(&c);
    upd.settings.env_label = "prod".to_owned();
    upd.settings.sensitive_columns = vec!["public.users.email".to_owned()];
    let db_save = Arc::clone(&f.db);
    let save_task = tokio::spawn(async move { db_save.save(SaveInput { draft: upd, ..Default::default() }).await });

    tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.unwrap();

    let q_err = f.db.agent_query(call_of(&c, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(q_err.code(), Code::DatabaseAgentRefused, "{q_err:?}");
    assert!(q_err.message().contains("connection changed"), "{q_err:?}");

    let e_err = f.db.agent_explain(call_of(&c, "SELECT 1", AgentLimits::default(), CancellationToken::new(), None)).await.unwrap_err();
    assert_eq!(e_err.code(), Code::DatabaseAgentRefused, "{e_err:?}");
    assert!(e_err.message().contains("connection changed"), "{e_err:?}");

    let s_err =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &c.id,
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
        .unwrap_err();
    assert_eq!(s_err.code(), Code::DatabaseAgentRefused, "{s_err:?}");
    assert!(s_err.message().contains("connection changed"), "{s_err:?}");

    release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), save_task).await.unwrap().unwrap().unwrap();
}

#[tokio::test]
async fn peek_secret_refuses_when_endpoint_changed() {
    let f = Fixture::new().await;
    let mut d = conn_draft("peek-ep", 5432, "dev", vec![]);
    d.auth = Some(crate::Auth::UserPassword);
    d.save_mode = Some(SaveMode::Forever);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    let old = f.save(d, "pw-1").await.unwrap();

    let ok = f.db.peek_secret(&old, Slot::Password).await.unwrap();
    assert_eq!(ok.as_deref().map(AsRef::as_ref), Some(b"pw-1".as_slice()));

    // Upgrade ssl_mode (Disable -> VerifyFull): same_endpoint(&stored, &old) is true,
    // same_endpoint(&old, &stored) is false.
    let mut up = draft_of(&old);
    up.ssl_mode = SslChoice::Mode(SslMode::VerifyFull);
    let upgraded = f.db.save(SaveInput { draft: up, ..Default::default() }).await.unwrap();
    let err_up = f.db.peek_secret(&old, Slot::Password).await.unwrap_err();
    assert_eq!(err_up.code(), Code::FailedPrecondition, "{err_up:?}");
    assert!(err_up.message().contains("connection changed"), "{err_up:?}");

    // Downgrade ssl_mode (VerifyFull -> Disable): same_endpoint(&stored, &upgraded) is false,
    // same_endpoint(&upgraded, &stored) is true.
    let mut down = draft_of(&upgraded);
    down.ssl_mode = SslChoice::Mode(SslMode::Disable);
    let downgraded =
        f.db.save(SaveInput {
            draft: down,
            secrets: Secrets { password: Secret::new(b"pw-2".to_vec()), ..Default::default() },
            ..Default::default()
        })
        .await
        .unwrap();
    let err_down = f.db.peek_secret(&upgraded, Slot::Password).await.unwrap_err();
    assert_eq!(err_down.code(), Code::FailedPrecondition, "{err_down:?}");
    assert!(err_down.message().contains("connection changed"), "{err_down:?}");

    // Different host: both directions are false.
    let mut moved = draft_of(&downgraded);
    moved.settings.host = "127.0.0.2".to_owned();
    let _moved =
        f.db.save(SaveInput {
            draft: moved,
            secrets: Secrets { password: Secret::new(b"pw-3".to_vec()), ..Default::default() },
            ..Default::default()
        })
        .await
        .unwrap();
    let err_host = f.db.peek_secret(&downgraded, Slot::Password).await.unwrap_err();
    assert_eq!(err_host.code(), Code::FailedPrecondition, "{err_host:?}");
    assert!(err_host.message().contains("connection changed"), "{err_host:?}");
}

#[tokio::test]
async fn save_hold_is_scoped_to_database_instance() {
    let f1 = Fixture::new().await;
    let f2 = Fixture::new().await;
    let c1 = f1.save(conn_draft("inst-1", 5432, "dev", vec![]), "").await.unwrap();
    let c2 = f2.save(conn_draft("inst-2", 5432, "dev", vec![]), "").await.unwrap();
    assert_eq!(c1.id, c2.id, "fixtures must share the same connection id to prove isolation");

    let (entered, release) = f1.db.hold_save_before_pool_close(&c1.id);

    // Saving the same id on f2 must neither block on nor consume f1's hold.
    let mut upd2 = draft_of(&c2);
    upd2.settings.env_label = "staging".to_owned();
    let saved2_res = tokio::time::timeout(Duration::from_secs(2), f2.db.save(SaveInput { draft: upd2, ..Default::default() })).await;
    assert!(saved2_res.is_ok(), "save on second Fixture must not block on first Fixture's hold");
    let saved2 = saved2_res.unwrap().unwrap();
    assert_eq!(saved2.settings.env_label, "staging");

    // f1's hold must still fire when saving c1 on f1.
    let mut upd1 = draft_of(&c1);
    upd1.settings.env_label = "prod".to_owned();
    let db1 = Arc::clone(&f1.db);
    let save_task = tokio::spawn(async move { db1.save(SaveInput { draft: upd1, ..Default::default() }).await });

    assert!(
        tokio::time::timeout(Duration::from_secs(2), entered.notified()).await.is_ok(),
        "hold on first Fixture must not be consumed by second Fixture"
    );
    assert!(!save_task.is_finished(), "save on first Fixture must stay held until released");

    release.notify_one();
    let saved1 = tokio::time::timeout(Duration::from_secs(2), save_task).await.unwrap().unwrap().unwrap();
    assert_eq!(saved1.settings.env_label, "prod");
}
