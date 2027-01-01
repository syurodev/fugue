//! End-to-end served RPC tests for the agent database read tools through `SessionToolService`
//! (`ListTools` and `CallTool`).

use fugue_proto::generated::fugue::database::v1 as dbpb;
use fugue_proto::generated::fugue::sessiontools::v1 as pb;
use serde_json::Value;

use super::{Client, Host, Setup, DEADLINE};
use crate::services::database::agent::{DB_CONNECTIONS_TOOL, DB_EXPLAIN_TOOL, DB_QUERY_TOOL};

async fn started() -> (Host, Client) {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    (host, app)
}

#[tokio::test(flavor = "multi_thread")]
async fn database_read_tools_are_listed_for_every_role_and_run_through_call_tool() {
    let (host, app) = started().await;

    // Seed one global connection via DatabaseService.
    let _: dbpb::SaveConnectionResponse = app
        .0
        .unary(
            "/fugue.database.v1.DatabaseService/SaveConnection",
            dbpb::SaveConnectionRequest {
                connection: Some(dbpb::DbConnection {
                    name: "main-db".to_owned(),
                    engine: dbpb::DbEngine::DB_ENGINE_POSTGRES.into(),
                    host: "internal.db.local".to_owned(),
                    port: 5432,
                    database: "appdb".to_owned(),
                    user: "readonly".to_owned(),
                    auth: dbpb::DbAuth::DB_AUTH_NONE.into(),
                    save_mode: dbpb::DbSaveMode::DB_SAVE_MODE_NEVER.into(),
                    ssl: Some(dbpb::DbSsl { mode: dbpb::DbSslMode::DB_SSL_MODE_DISABLE.into(), ..Default::default() }).into(),
                    env_label: "dev".to_owned(),
                    scope_kind: dbpb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(DEADLINE),
        )
        .await
        .unwrap();

    // Every role sees the 3 read-only database tools.
    let groups = host.core.vendors.tokens().groups();
    for role in ["assistant", "member", "team_manager", ""] {
        let names: Vec<&str> = groups.tools(role).iter().map(|t| t.name).collect();
        for tool in [DB_CONNECTIONS_TOOL, DB_QUERY_TOOL, DB_EXPLAIN_TOOL] {
            assert!(names.contains(&tool), "role={role:?} missing {tool}");
        }
    }

    // Call `fugue_db_connections` through SessionToolService/CallTool with a real session binding.
    let (token, _grant) = host.core.vendors.tokens().mint("sess-db-1", "assistant", "w1").unwrap();
    let binding = host.core.vendors.tokens().verify(&token).unwrap();
    let (group, name) = groups.find("assistant", DB_CONNECTIONS_TOOL).unwrap();

    // Session record has no workspace yet -> refused cleanly.
    let no_ws = group.call(&binding, name, b"{}".to_vec()).await;
    assert!(no_ws.is_error);

    // Record session with workspace `w1` -> answers connection without host/user/port/database.
    let rec = fugue_vendorstore::Session {
        id: "sess-db-1".to_owned(),
        vendor: "claude".to_owned(),
        account_id: "acct-1".to_owned(),
        role: "assistant".to_owned(),
        workspace_id: "w1".to_owned(),
        state: "running".to_owned(),
        approval_mode: "ask".to_owned(),
        ..Default::default()
    };
    host.core.transcripts.records().create_session(rec).await.unwrap();
    let ok = group.call(&binding, name, b"{}".to_vec()).await;
    assert!(!ok.is_error, "{}", ok.text);
    let body: Value = serde_json::from_str(&ok.text).unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["data"]["connections"][0]["name"], "main-db");
    assert!(!ok.text.contains("internal.db.local") && !ok.text.contains("readonly") && !ok.text.contains("appdb"));

    // Verify wire CallTool refuses unattached client.
    let cli = host.connect().await;
    let err = cli
        .0
        .unary::<_, pb::CallToolResponse>(
            "/fugue.sessiontools.v1.SessionToolService/CallTool",
            pb::CallToolRequest { name: DB_CONNECTIONS_TOOL.to_owned(), arguments: b"{}".to_vec(), ..Default::default() },
            Some(DEADLINE),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "permission_denied");

    host.stop().await;
}
