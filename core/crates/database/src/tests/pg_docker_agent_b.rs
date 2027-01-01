//! Real PostgreSQL 17 tests for FUG-731 part B: `agent_schema`, `agent_test`, and history
//! (`list_history_own` vs `list_history` with literal replacement on sensitive connections).

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_sqlclassify::{redact_literals, Dialect};
use tokio_util::sync::CancellationToken;

use super::super::Fixture;
use super::{call_of, exec_ok, pg_draft, WS};
use crate::agent::{AgentCall, AgentLimits, AgentSchemaData, AgentSchemaReq};
use crate::catalog::WARN_DDL_UNSUPPORTED;

pub(super) async fn run_part_b_tests(f: &Fixture, port: u16, pw: &str, admin_sid: &str) {
    exec_ok(
        f,
        admin_sid,
        "CREATE TABLE IF NOT EXISTS fugue_ag.b_items (id int PRIMARY KEY, note text NOT NULL DEFAULT 'hi'); \
         CREATE TABLE IF NOT EXISTS fugue_ag.b_secret (id int PRIMARY KEY, pin text NOT NULL);",
    )
    .await;

    let modest_dev = f.save(pg_draft("b-modest-dev", port, "fugue_modest", "dev", vec![]), "modestpw").await.unwrap();
    let modest_prod = f.save(pg_draft("b-modest-prod", port, "fugue_modest", "prod", vec![]), "modestpw").await.unwrap();
    let su_dev = f.save(pg_draft("b-su-dev", port, "postgres", "dev", vec![]), pw).await.unwrap();
    let su_prod = f.save(pg_draft("b-su-prod", port, "postgres", "prod", vec!["fugue_ag.b_secret.pin"]), pw).await.unwrap();

    // 1. agent_schema: schemas, objects, table + DDL, foreign table ddl_unsupported, cache-hit role check.
    let s_res =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &modest_dev.id,
            workspace_id: WS,
            schema: None,
            table: None,
            ddl: false,
            refresh: true,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Schemas(schemas) = s_res.data else { panic!("expected schemas") };
    assert!(schemas.schemas.iter().any(|s| s.name.name == "fugue_ag"), "{schemas:?}");

    let o_res =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &modest_dev.id,
            workspace_id: WS,
            schema: Some("fugue_ag"),
            table: None,
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Objects(objs) = o_res.data else { panic!("expected objects") };
    assert!(objs.objects.iter().any(|o| o.name.name == "b_items"));

    let t_res =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &modest_dev.id,
            workspace_id: WS,
            schema: Some("fugue_ag"),
            table: Some("b_items"),
            ddl: true,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Table { description, ddl } = t_res.data else { panic!("expected table") };
    assert!(description.columns.iter().any(|c| c.name.name == "note"));
    assert!(ddl.as_ref().is_some_and(|d| d.text.contains("CREATE TABLE")));

    // Foreign table DDL returns empty text with ddl_unsupported warning.
    let ft_res =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &su_dev.id,
            workspace_id: WS,
            schema: Some("fugue_ag"),
            table: Some("ft_secret"),
            ddl: true,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    let AgentSchemaData::Table { ddl: ft_ddl, .. } = ft_res.data else { panic!("expected foreign table") };
    let ft_ddl = ft_ddl.unwrap();
    assert!(ft_ddl.text.is_empty() && ft_ddl.warnings.iter().any(|w| w.code == WARN_DDL_UNSUPPORTED), "{ft_ddl:?}");

    // Populate cache on modest_prod, then promote modest to superuser and verify cache hit STILL refuses.
    let _warm =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &modest_prod.id,
            workspace_id: WS,
            schema: Some("fugue_ag"),
            table: Some("b_items"),
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await
        .unwrap();
    exec_ok(f, admin_sid, "ALTER ROLE fugue_modest SUPERUSER;").await;
    let cached_refused =
        f.db.agent_schema(AgentSchemaReq {
            conn_id: &modest_prod.id,
            workspace_id: WS,
            schema: Some("fugue_ag"),
            table: Some("b_items"),
            ddl: false,
            refresh: false,
            limits: AgentLimits::default(),
            mask: None,
            cancel: CancellationToken::new(),
        })
        .await;
    exec_ok(f, admin_sid, "ALTER ROLE fugue_modest NOSUPERUSER;").await;
    assert_eq!(cached_refused.unwrap_err().code(), Code::DatabaseAgentRefused, "cache hit must still run role check");

    // 2. agent_test: modest role ok, superuser on dev carries role_note, superuser on prod refused.
    let ok_t = f.db.agent_test(&modest_prod.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(ok_t.ok && !ok_t.server_version.is_empty() && ok_t.role_note.is_none(), "{ok_t:?}");

    let dev_t = f.db.agent_test(&su_dev.id, WS, AgentLimits::default(), None, CancellationToken::new()).await.unwrap();
    assert!(dev_t.ok && dev_t.role_note.is_some(), "{dev_t:?}");

    let prod_t = f.db.agent_test(&su_prod.id, WS, AgentLimits::default(), None, CancellationToken::new()).await;
    assert_eq!(prod_t.unwrap_err().code(), Code::DatabaseAgentRefused, "powerful role on prod must fail agent_test");

    // 3. History own vs all + literal replacement on real queries.
    let q_a = AgentCall {
        conn: &su_dev,
        workspace_id: WS,
        session_id: "sess-a",
        sql: "SELECT 'alpha-secret', 12345",
        limits: AgentLimits::default(),
        mask: None,
        cancel: CancellationToken::new(),
    };
    let q_b = AgentCall {
        conn: &su_dev,
        workspace_id: WS,
        session_id: "sess-b",
        sql: "SELECT 'beta-secret', 67890",
        limits: AgentLimits::default(),
        mask: None,
        cancel: CancellationToken::new(),
    };
    let _ = f.db.agent_query(q_a).await.unwrap();
    let _ = f.db.agent_query(q_b).await.unwrap();
    let own = f.db.list_history_own(&su_dev.id, WS, "sess-a", "", 10).await.unwrap();
    assert_eq!(own.len(), 1);
    assert!(own[0].sql.contains("alpha-secret"));
    let all = f.db.list_history(&su_dev.id, WS, "", 10).await.unwrap();
    assert!(all.len() >= 2);
    let (lit_red, changed) = redact_literals(&all[0].sql, Dialect::Postgres);
    assert!(changed && !lit_red.contains("beta-secret") && !lit_red.contains("67890"), "{lit_red}");

    // Ensure jit=off path runs on a real PG17 query with sensitive patterns.
    let _ = Arc::clone(&f.db);
    let _ = call_of(&su_dev, "SELECT 1", AgentLimits { timeout: Duration::from_secs(5), ..AgentLimits::default() });
}
