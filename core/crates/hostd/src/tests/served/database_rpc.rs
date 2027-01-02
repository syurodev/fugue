//! The database connections as a client reaches them.

use std::sync::Arc;
use std::time::Duration;

use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_rpc::{encode_message, CallError};
use fugue_storage::{db_error, Store};

use super::{Client, Host, Setup, DEADLINE};

/// What must be found nowhere but in the store, sealed.
const CANARY: &str = "canary-db-password-41c7";

/// One call of the service, answered as `$response`.
macro_rules! call {
    ($client:expr, $method:literal, $request:expr, $response:ident) => {{
        let procedure = concat!("/fugue.database.v1.DatabaseService/", $method);
        let answer: Result<pb::$response, CallError> = $client.0.unary(procedure, $request, Some(DEADLINE)).await;
        answer
    }};
}

fn connection(name: &str) -> pb::DbConnection {
    pb::DbConnection {
        name: name.to_owned(),
        engine: pb::DbEngine::DB_ENGINE_POSTGRES.into(),
        host: "db.example".to_owned(),
        user: "app".to_owned(),
        env_label: "prod".to_owned(),
        auth: pb::DbAuth::DB_AUTH_USER_PASSWORD.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_FOREVER.into(),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_GLOBAL.into(),
        ..Default::default()
    }
}

fn save(connection: pb::DbConnection, password: &str) -> pb::SaveConnectionRequest {
    pb::SaveConnectionRequest { connection: connection.into(), password: password.as_bytes().to_vec(), ..Default::default() }
}

fn refusal<T>(result: Result<T, CallError>) -> (&'static str, String) {
    let error = result.err().unwrap();
    (error.code, error.host_message.unwrap_or_default())
}

async fn saved(client: &Client, request: pb::SaveConnectionRequest) -> Result<pb::DbConnection, CallError> {
    let response = call!(client, "SaveConnection", request, SaveConnectionResponse)?;
    Ok(response.connection.into_option().unwrap())
}

async fn list(client: &Client) -> pb::ListConnectionsResponse {
    call!(client, "ListConnections", pb::ListConnectionsRequest::default(), ListConnectionsResponse).unwrap()
}

async fn started() -> (Host, Client) {
    let host = Host::start(Setup { keyring: true, ..Default::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    (host, app)
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_app_is_served() {
    let (host, app) = started().await;
    for kind in [hostpb::ClientKind::CLIENT_KIND_CLI, hostpb::ClientKind::CLIENT_KIND_TUI, hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND] {
        let other = host.client(kind).await;
        // A request without a connection: the caller is refused before it is looked at.
        for refused in [
            refusal(call!(other, "SaveConnection", pb::SaveConnectionRequest::default(), SaveConnectionResponse)),
            refusal(call!(other, "ListConnections", pb::ListConnectionsRequest::default(), ListConnectionsResponse)),
            refusal(call!(other, "ParseConnectionURL", pb::ParseConnectionURLRequest::default(), ParseConnectionURLResponse)),
        ] {
            assert_eq!(refused.0, "permission_denied", "{kind:?}: {}", refused.1);
        }
    }
    let empty = call!(app, "SaveConnection", pb::SaveConnectionRequest::default(), SaveConnectionResponse);
    assert_eq!(refusal(empty).0, "invalid_argument");
    // Non-app callers cannot list databases, browse tables, or count rows either.
    let cli = host.client(hostpb::ClientKind::CLIENT_KIND_CLI).await;
    assert_eq!(refusal(call!(cli, "ListDatabases", pb::ListDatabasesRequest::default(), ListDatabasesResponse)).0, "permission_denied");
    assert_eq!(refusal(call!(cli, "BrowseTable", pb::BrowseTableRequest::default(), BrowseTableResponse)).0, "permission_denied");
    assert_eq!(refusal(call!(cli, "CountRows", pb::CountRowsRequest::default(), CountRowsResponse)).0, "permission_denied");
    assert_eq!(
        refusal(call!(cli, "RegisterExportGrant", pb::RegisterExportGrantRequest::default(), RegisterExportGrantResponse)).0,
        "permission_denied"
    );
    assert_eq!(refusal(call!(cli, "ExportResult", pb::ExportResultRequest::default(), ExportResultResponse)).0, "permission_denied");
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_is_in_no_answer_error_or_log() {
    let (host, app) = started().await;
    let mut seen = Vec::new();
    let mut answer = |bytes: Vec<u8>| seen.extend(bytes);

    let first = saved(&app, save(connection("shop"), CANARY)).await.unwrap();
    assert!(first.has_password && first.prod_like);
    assert_eq!((first.port, first.warn_before_prod_writes), (5432, Some(true)));
    assert_eq!(first.ssl.mode.as_known(), Some(pb::DbSslMode::DB_SSL_MODE_REQUIRE));
    answer(encode_message(&first));
    let url = format!("mysql://app:{CANARY}@10.0.0.5:3307/shop");
    let request = pb::ParseConnectionURLRequest { url, ..Default::default() };
    let parsed = call!(app, "ParseConnectionURL", request, ParseConnectionURLResponse).unwrap();
    assert!(parsed.password_present && !parsed.pending_id.is_empty());
    assert_eq!((parsed.connection.port, parsed.connection.created_at.seconds), (3307, -62_135_596_800));
    answer(encode_message(&parsed));
    let elsewhere = pb::SaveConnectionRequest { pending_id: parsed.pending_id.clone(), ..save(connection("moved"), "") };
    let refused = refusal(saved(&app, elsewhere).await);
    assert_eq!(refused.0, "invalid_argument", "{}", refused.1);
    answer(refused.1.into_bytes());
    for url in [format!("postgres://u:{CANARY}@h h/x"), format!("redis://u:{CANARY}@h/x")] {
        let request = pb::ParseConnectionURLRequest { url, ..Default::default() };
        let refused = refusal(call!(app, "ParseConnectionURL", request, ParseConnectionURLResponse));
        assert_eq!(refused, ("invalid_argument", "parse database url".to_owned()));
    }
    let duplicate = pb::DuplicateConnectionRequest { id: first.id.clone(), ..Default::default() };
    let copy = call!(app, "DuplicateConnection", duplicate, DuplicateConnectionResponse).unwrap();
    assert!(!copy.connection.has_password);
    let listed = list(&app).await;
    assert_eq!((listed.connections.len(), listed.details_withheld), (2, false));
    answer(encode_message(&listed));

    let never = pb::DbConnection { save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(), ..connection("asked") };
    let never = saved(&app, save(never, "")).await.unwrap();
    let provide = |id: &str| pb::ProvidePasswordRequest { id: id.to_owned(), password: CANARY.into(), ..Default::default() };
    call!(app, "ProvidePassword", provide(&never.id), ProvidePasswordResponse).unwrap();
    let refused = refusal(call!(app, "ProvidePassword", provide(&first.id), ProvidePasswordResponse));
    assert_eq!(refused, ("invalid_argument", "provide database password".to_owned()));

    app.lock(vaultpb::LockRequest::default()).await.unwrap();
    let locked = list(&app).await;
    assert!(locked.details_withheld);
    assert!(locked.connections.iter().all(|c| !c.name.is_empty() && c.host.is_empty() && c.user.is_empty()));
    let refused = refusal(saved(&app, save(connection("late"), CANARY)).await);
    assert_eq!(refused.0, "failed_precondition");
    answer(refused.1.into_bytes());

    answer(host.log().into_bytes());
    assert!(!String::from_utf8_lossy(&seen).contains(CANARY));
    host.stop().await;
}

async fn entries(store: &Store) -> i64 {
    let count = store
        .call(|conn| conn.query_row("SELECT COUNT(*) FROM database_history", [], |r| r.get::<_, i64>(0)).map_err(|e| db_error("count", e)));
    count.await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn history_is_listed_cleared_and_pruned_at_an_unlock() {
    let (host, app) = started().await;
    let first = saved(&app, save(connection("shop"), "")).await.unwrap();
    let listing = || pb::ListHistoryRequest { connection_id: first.id.clone(), ..Default::default() };
    let listed = call!(app, "ListHistory", listing(), ListHistoryResponse).unwrap();
    assert!(listed.entries.is_empty());
    app.lock(vaultpb::LockRequest::default()).await.unwrap();

    // An entry older than the retention, as another host left it.
    let id = first.id.clone();
    let insert = host.core.store.call(move |conn| {
        conn.execute("INSERT INTO database_history VALUES ('old', ?1, 1000, 'v1', x'00')", [id]).map_err(|e| db_error("insert", e))
    });
    insert.await.unwrap();
    host.unlock(&app).await;
    let store = Arc::clone(&host.core.store);
    let pruned = tokio::time::timeout(DEADLINE, async {
        while entries(&store).await != 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert!(pruned.await.is_ok(), "the old entry was not pruned");

    let clear = pb::ClearHistoryRequest { connection_id: first.id.clone(), ..Default::default() };
    let cleared = call!(app, "ClearHistory", clear, ClearHistoryResponse).unwrap();
    assert_eq!(cleared.cleared, 0);
    let delete = pb::DeleteConnectionRequest { id: first.id.clone(), ..Default::default() };
    call!(app, "DeleteConnection", delete, DeleteConnectionResponse).unwrap();
    let get = pb::GetConnectionRequest { id: first.id, ..Default::default() };
    let gone = refusal(call!(app, "GetConnection", get, GetConnectionResponse));
    assert_eq!(gone, ("not_found", "get database connection".to_owned()));
    host.stop().await;
}

/// All but the SSH configuration, which this host cannot check yet: see the tests of `wire`.
#[tokio::test(flavor = "multi_thread")]
async fn every_field_of_a_connection_survives_the_wire() {
    let (host, app) = started().await;
    let mut given = pb::DbConnection {
        name: "full".to_owned(),
        engine: pb::DbEngine::DB_ENGINE_MYSQL.into(),
        host: "db.internal".to_owned(),
        port: 4406,
        database: "shop".to_owned(),
        user: "auditor".to_owned(),
        auth: pb::DbAuth::DB_AUTH_USER_PASSWORD.into(),
        save_mode: pb::DbSaveMode::DB_SAVE_MODE_FOREVER.into(),
        env_label: "uat".to_owned(),
        color: "#a1b2c3".to_owned(),
        comment: "read only".to_owned(),
        schema_filter: vec!["public".to_owned(), "audit".to_owned()],
        sensitive_columns: vec!["users.email".to_owned(), "cards.number".to_owned()],
        warn_before_prod_writes: Some(false),
        scope_kind: pb::DbScopeKind::DB_SCOPE_KIND_WORKSPACE.into(),
        workspace_id: "ws-1".to_owned(),
        ..Default::default()
    };
    let ssl = given.ssl.get_or_insert_default();
    ssl.mode = pb::DbSslMode::DB_SSL_MODE_VERIFY_CA.into();
    ssl.ca_path = "/certs/ca.pem".to_owned();
    ssl.cert_path = "/certs/client.pem".to_owned();
    ssl.key_path = "/certs/client.key".to_owned();

    let request = pb::SaveConnectionRequest { key_password: CANARY.as_bytes().to_vec(), ..save(given.clone(), CANARY) };
    let stored = saved(&app, request).await.unwrap();
    assert!(!stored.id.is_empty() && stored.created_at.seconds > 0 && stored.updated_at.seconds > 0);
    let expected = |stored: &pb::DbConnection, given: &pb::DbConnection, secrets: (bool, bool)| pb::DbConnection {
        id: stored.id.clone(),
        has_password: secrets.0,
        has_key_password: secrets.1,
        created_at: stored.created_at.clone(),
        updated_at: stored.updated_at.clone(),
        ..given.clone()
    };
    assert_eq!(stored, expected(&stored, &given, (true, true)));
    let get = |id: &str| pb::GetConnectionRequest { id: id.to_owned(), workspace_id: "ws-1".to_owned(), ..Default::default() };
    let read = call!(app, "GetConnection", get(&stored.id), GetConnectionResponse).unwrap();
    assert_eq!(read.connection.into_option().unwrap(), stored);

    let changed_to = pb::DbConnection {
        id: stored.id.clone(),
        comment: "changed".to_owned(),
        sensitive_columns: vec!["users.phone".to_owned()],
        ..given.clone()
    };
    let cleared = pb::SaveConnectionRequest { clear_key_password: true, ..save(changed_to.clone(), "") };
    let changed = saved(&app, cleared).await.unwrap();
    assert_eq!(changed, expected(&changed, &changed_to, (true, false)));
    assert_eq!(changed.id, stored.id);

    let duplicate = pb::DuplicateConnectionRequest { id: stored.id.clone(), workspace_id: "ws-1".to_owned(), ..Default::default() };
    let copy = call!(app, "DuplicateConnection", duplicate, DuplicateConnectionResponse).unwrap();
    let copy = copy.connection.into_option().unwrap();
    let copied = pb::DbConnection { name: "full (copy)".to_owned(), ..changed_to };
    assert_eq!(copy, expected(&copy, &copied, (false, false)));
    assert_ne!(copy.id, stored.id);
    host.stop().await;
}

async fn detail_code(host: &Host, method: &str, json_body: &str) -> String {
    use base64::engine::general_purpose::STANDARD_NO_PAD;
    use base64::Engine;
    use fugue_rpc::decode_message;

    let mut raw = super::callers::hello(host, Some("CLIENT_KIND_APP")).await;
    let path = format!("fugue.database.v1.DatabaseService/{method}");
    super::callers::send(&mut raw, &path, "application/json", "", json_body.as_bytes()).await;
    let resp = super::whole::answer(&mut raw).await;
    let body = resp.split_once("\r\n\r\n").unwrap().1;
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
    let value_b64 = parsed["details"][0]["value"].as_str().unwrap();
    let detail_bytes = STANDARD_NO_PAD.decode(value_b64).unwrap();
    let detail: hostpb::ErrorDetail = decode_message(&detail_bytes).unwrap();
    detail.code
}

#[tokio::test(flavor = "multi_thread")]
async fn password_expired_and_connection_changed_codes_reach_the_wire() {
    let (host, app) = started().await;
    let stored = saved(&app, save(connection("shop"), "old-pw")).await.unwrap();

    let mut expired_req = save(stored.clone(), "");
    expired_req.pending_id = "missing-pending-id".to_owned();
    assert_eq!(refusal(saved(&app, expired_req).await).0, "failed_precondition");
    let expired_json = format!(
        r#"{{"connection":{{"id":"{}","name":"shop","engine":"DB_ENGINE_POSTGRES","host":"db.example","user":"app","envLabel":"prod","auth":"DB_AUTH_USER_PASSWORD","saveMode":"DB_SAVE_MODE_FOREVER","scopeKind":"DB_SCOPE_KIND_GLOBAL"}},"pendingId":"missing-pending-id"}}"#,
        stored.id
    );
    assert_eq!(detail_code(&host, "SaveConnection", &expired_json).await, "database.password_expired");

    let never = pb::DbConnection { save_mode: pb::DbSaveMode::DB_SAVE_MODE_NEVER.into(), ..connection("asked") };
    let never = saved(&app, save(never, "")).await.unwrap();
    let first_stamp = never.updated_at.clone().into_option().unwrap();
    let match_req = pb::ProvidePasswordRequest {
        id: never.id.clone(),
        password: CANARY.into(),
        expected_updated_at: Some(first_stamp).into(),
        ..Default::default()
    };
    call!(app, "ProvidePassword", match_req, ProvidePasswordResponse).unwrap();

    let mut stale_req = pb::ProvidePasswordRequest { id: never.id.clone(), password: CANARY.into(), ..Default::default() };
    let _ = stale_req.expected_updated_at.get_or_insert_default();
    assert_eq!(refusal(call!(app, "ProvidePassword", stale_req, ProvidePasswordResponse)).0, "failed_precondition");
    let stale_json = format!(r#"{{"id":"{}","password":"YQ==","expectedUpdatedAt":"1970-01-01T00:00:00Z"}}"#, never.id);
    assert_eq!(detail_code(&host, "ProvidePassword", &stale_json).await, "database.connection_changed");

    let untagged = pb::ProvidePasswordRequest { id: never.id.clone(), password: CANARY.into(), ..Default::default() };
    call!(app, "ProvidePassword", untagged, ProvidePasswordResponse).unwrap();
    host.stop().await;
}

#[path = "database_rpc_browse.rs"]
mod browse;
#[path = "database_rpc_catalog.rs"]
mod catalog;
#[path = "database_rpc_export.rs"]
mod export;
#[path = "database_rpc_list.rs"]
mod list_databases;
#[path = "database_rpc_mysql.rs"]
mod mysql;
#[path = "database_rpc_owner.rs"]
mod owner;
#[path = "database_rpc_paging.rs"]
mod paging;
#[path = "database_rpc_session.rs"]
mod session;
#[path = "database_rpc_ssh.rs"]
mod ssh;
#[path = "database_rpc_testconn.rs"]
mod testconn;
