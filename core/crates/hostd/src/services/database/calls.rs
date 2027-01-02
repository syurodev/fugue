//! The methods. A request that holds a password or a URL is taken apart first, so that what it
//! holds is wiped on drop; no request is ever formatted.

use std::sync::Arc;

use fugue_database::{Database, Listing, SaveInput, Secrets, StepEvent, TestInput, TestResult};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::{BoxEventStream, RpcResult};
use futures::stream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{refused, wire};
use crate::errors::rpc_error;

pub(super) struct SaveArgs {
    connection: Option<pb::DbConnection>,
    secrets: Secrets,
    clear_password: bool,
    clear_key_password: bool,
    pending_id: String,
}

pub(super) struct ProvideArgs {
    id: String,
    workspace_id: String,
    secrets: Secrets,
    expected_updated_at: Option<(i64, i32)>,
}

pub(super) fn take_save(req: pb::SaveConnectionRequest) -> SaveArgs {
    SaveArgs {
        connection: req.connection.into_option(),
        secrets: Secrets { password: Secret::new(req.password), key_password: Secret::new(req.key_password) },
        clear_password: req.clear_password,
        clear_key_password: req.clear_key_password,
        pending_id: req.pending_id,
    }
}

pub(super) fn take_url(req: pb::ParseConnectionURLRequest) -> Secret<String> {
    Secret::new(req.url)
}

pub(super) fn take_provided(req: pb::ProvidePasswordRequest) -> ProvideArgs {
    let expected_updated_at = req.expected_updated_at.as_option().map(|ts| (ts.seconds, ts.nanos));
    ProvideArgs {
        id: req.id,
        workspace_id: req.workspace_id,
        secrets: Secrets { password: Secret::new(req.password), key_password: Secret::new(req.key_password) },
        expected_updated_at,
    }
}

pub(super) async fn list(db: Arc<Database>, req: pb::ListConnectionsRequest) -> RpcResult<pb::ListConnectionsResponse> {
    let listing = db.list(&req.workspace_id).await.map_err(refused("list database connections"))?;
    let (connections, details_withheld) = match listing {
        Listing::Full(all) => (all.iter().map(wire::listed).collect(), false),
        Listing::Withheld(all) => (all.iter().map(wire::summary).collect(), true),
    };
    Ok(pb::ListConnectionsResponse { connections, details_withheld, ..Default::default() })
}

pub(super) async fn get(db: Arc<Database>, req: pb::GetConnectionRequest) -> RpcResult<pb::GetConnectionResponse> {
    let found = db.get(&req.id, &req.workspace_id).await.map_err(refused("get database connection"))?;
    Ok(pb::GetConnectionResponse { connection: wire::connection(&found).into(), ..Default::default() })
}

pub(super) async fn save(db: Arc<Database>, args: SaveArgs) -> RpcResult<pb::SaveConnectionResponse> {
    let given = args.connection.ok_or_else(|| rpc_error(&Error::new(Code::InvalidArgument, "connection is required")))?;
    let input = SaveInput {
        draft: wire::draft(given)?,
        secrets: args.secrets,
        clear_password: args.clear_password,
        clear_key_password: args.clear_key_password,
        pending_id: args.pending_id,
    };
    let saved = db.save(input).await.map_err(refused("save database connection"))?;
    Ok(pb::SaveConnectionResponse { connection: wire::connection(&saved).into(), ..Default::default() })
}

pub(super) async fn delete(db: Arc<Database>, req: pb::DeleteConnectionRequest) -> RpcResult<pb::DeleteConnectionResponse> {
    db.delete(req.id, req.workspace_id).await.map_err(refused("delete database connection"))?;
    Ok(pb::DeleteConnectionResponse::default())
}

pub(super) async fn duplicate(db: Arc<Database>, req: pb::DuplicateConnectionRequest) -> RpcResult<pb::DuplicateConnectionResponse> {
    let copy = db.duplicate(req.id, req.workspace_id, req.name).await.map_err(refused("duplicate database connection"))?;
    Ok(pb::DuplicateConnectionResponse { connection: wire::connection(&copy).into(), ..Default::default() })
}

pub(super) async fn parse_url(db: Arc<Database>, url: Secret<String>) -> RpcResult<pb::ParseConnectionURLResponse> {
    let found = db.parse_url(url.reveal()).await.map_err(refused("parse database url"))?;
    Ok(pb::ParseConnectionURLResponse {
        connection: wire::parsed(&found.draft).into(),
        password_present: found.password_present,
        pending_id: found.pending_id,
        ..Default::default()
    })
}

pub(super) async fn provide_password(db: Arc<Database>, args: ProvideArgs) -> RpcResult<pb::ProvidePasswordResponse> {
    let ProvideArgs { id, workspace_id, secrets, expected_updated_at } = args;
    let expected_updated_at = expected_updated_at.map(|(seconds, nanos)| wire::timestamp(seconds, nanos)).transpose()?;
    db.provide_secret(&id, &workspace_id, secrets, expected_updated_at).await.map_err(refused("provide database password"))?;
    Ok(pb::ProvidePasswordResponse::default())
}

pub(super) async fn list_databases(db: Arc<Database>, req: pb::ListDatabasesRequest) -> RpcResult<pb::ListDatabasesResponse> {
    let databases = db.list_databases(&req.id, &req.workspace_id).await.map_err(refused("list databases"))?;
    Ok(pb::ListDatabasesResponse { databases, ..Default::default() })
}

pub(super) async fn list_history(db: Arc<Database>, req: pb::ListHistoryRequest) -> RpcResult<pb::ListHistoryResponse> {
    let limit = usize::try_from(req.limit).unwrap_or(usize::MAX);
    let found = db.list_history(&req.connection_id, &req.workspace_id, &req.search, limit).await;
    let entries = found.map_err(refused("list database history"))?.into_iter().map(wire::entry).collect();
    Ok(pb::ListHistoryResponse { entries, ..Default::default() })
}

pub(super) struct TestArgs {
    connection: Option<pb::DbConnection>,
    workspace_id: String,
    secrets: Secrets,
    pending_id: String,
}

pub(super) fn take_test(req: pb::TestConnectionRequest) -> TestArgs {
    TestArgs {
        connection: req.connection.into_option(),
        workspace_id: req.workspace_id,
        secrets: Secrets { password: Secret::new(req.password), key_password: Secret::new(req.key_password) },
        pending_id: req.pending_id,
    }
}

enum TestStreamItem {
    Step(StepEvent),
    Done(TestResult),
    Failed(Error),
}

pub(super) async fn test_connection(db: Arc<Database>, args: TestArgs) -> RpcResult<BoxEventStream<pb::TestConnectionResponse>> {
    let given = args.connection.ok_or_else(|| rpc_error(&Error::new(Code::InvalidArgument, "connection is required")))?;
    let input =
        TestInput { draft: wire::draft(given)?, workspace_id: args.workspace_id, secrets: args.secrets, pending_id: args.pending_id };
    let (tx, rx) = mpsc::channel(16);
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();
    tokio::spawn(async move {
        let tx_step = tx.clone();
        let res = db
            .test_connection(input, task_cancel, move |step| {
                let _ = tx_step.try_send(TestStreamItem::Step(step));
            })
            .await;
        match res {
            Ok(result) => {
                let _ = tx.send(TestStreamItem::Done(result)).await;
            }
            Err(err) => {
                let _ = tx.send(TestStreamItem::Failed(err)).await;
            }
        }
    });
    let drop_guard = cancel.drop_guard();
    Ok(Box::pin(stream::unfold((rx, Some(drop_guard)), |(mut rx, guard)| async move {
        let item = rx.recv().await?;
        let (msg, next_guard) = match item {
            TestStreamItem::Step(step) => (Ok(wire::test_step_response(&step)), guard),
            TestStreamItem::Done(result) => (Ok(wire::test_result_response(result)), None),
            TestStreamItem::Failed(err) => (Err(refused("test database connection")(err)), None),
        };
        Some((msg, (rx, next_guard)))
    })))
}

pub(super) async fn clear_history(db: Arc<Database>, req: pb::ClearHistoryRequest) -> RpcResult<pb::ClearHistoryResponse> {
    let cleared = db.clear_history(&req.connection_id, &req.workspace_id).await.map_err(refused("clear database history"))?;
    Ok(pb::ClearHistoryResponse { cleared: i64::try_from(cleared).unwrap_or(i64::MAX), ..Default::default() })
}
