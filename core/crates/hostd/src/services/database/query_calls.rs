//! RPC handlers for PostgreSQL query sessions: `OpenSession`, `CloseSession`, `RunQuery`,
//! `FetchPage`, `FetchCell`, `CancelQuery`, `TransactionState`, `Commit`, and `Rollback`.

use std::sync::Arc;

use fugue_database::{is_session_unimplemented, warning_reasons_of, Database, RunInput};
use fugue_platform::errcode::Error;
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_rpc::{ErrorCode, RpcError, RpcResult};

use super::{query_wire, refused};
use crate::errors::refusal;

pub(super) async fn open_session(db: Arc<Database>, req: pb::OpenSessionRequest) -> RpcResult<pb::OpenSessionResponse> {
    let info = db.open_session(&req.connection_id, &req.workspace_id, &req.database).await.map_err(|err| {
        if is_session_unimplemented(&err) {
            RpcError::new(ErrorCode::Unimplemented, err.message())
        } else {
            refused("open database session")(err)
        }
    })?;
    Ok(pb::OpenSessionResponse { session_id: info.session_id, ..Default::default() })
}

pub(super) async fn close_session(db: Arc<Database>, req: pb::CloseSessionRequest) -> RpcResult<pb::CloseSessionResponse> {
    db.close_session(&req.session_id, &req.workspace_id).await.map_err(refused("close database session"))?;
    Ok(pb::CloseSessionResponse::default())
}

pub(super) async fn run_query(db: Arc<Database>, req: pb::RunQueryRequest) -> RpcResult<pb::RunQueryResponse> {
    let input = RunInput {
        session_id: req.session_id,
        workspace_id: req.workspace_id,
        sql: req.sql,
        page_rows: usize::try_from(req.page_rows).unwrap_or(usize::MAX),
        acknowledged_warning: req.acknowledged_warning,
    };
    match db.run_query(input).await {
        Ok(out) => Ok(query_wire::run_output(out)),
        Err(err) => {
            if let Some(reasons) = warning_reasons_of(&err) {
                let detail = ErrorDetail { warning_reasons: reasons.to_vec(), ..Default::default() };
                let wrapped = Error::wrap(err.code(), "run database query", err);
                Err(refusal(&wrapped, detail))
            } else {
                Err(refused("run database query")(err))
            }
        }
    }
}

pub(super) async fn fetch_page(db: Arc<Database>, req: pb::FetchPageRequest) -> RpcResult<pb::FetchPageResponse> {
    let page_rows = usize::try_from(req.page_rows).unwrap_or(usize::MAX);
    let result = db.fetch_page(&req.session_id, &req.workspace_id, &req.query_id, page_rows).await.map_err(refused("fetch query page"))?;
    Ok(query_wire::fetch_page_output(result))
}

pub(super) async fn fetch_cell(db: Arc<Database>, req: pb::FetchCellRequest) -> RpcResult<pb::FetchCellResponse> {
    let cell = db
        .fetch_cell(&req.session_id, &req.workspace_id, &req.query_id, req.result_index, req.row, req.column)
        .await
        .map_err(refused("fetch query cell"))?;
    Ok(query_wire::fetch_cell_output(cell))
}

pub(super) async fn cancel_query(db: Arc<Database>, req: pb::CancelQueryRequest) -> RpcResult<pb::CancelQueryResponse> {
    let canceled = db.cancel_query(&req.session_id, &req.workspace_id).await.map_err(refused("cancel database query"))?;
    Ok(pb::CancelQueryResponse { canceled, ..Default::default() })
}

pub(super) async fn transaction_state(db: Arc<Database>, req: pb::TransactionStateRequest) -> RpcResult<pb::TransactionStateResponse> {
    let st = db.transaction_state(&req.session_id, &req.workspace_id).await.map_err(refused("read transaction state"))?;
    Ok(pb::TransactionStateResponse { state: query_wire::tx_state(st).into(), ..Default::default() })
}

pub(super) async fn commit(db: Arc<Database>, req: pb::CommitRequest) -> RpcResult<pb::CommitResponse> {
    let st = db.commit(&req.session_id, &req.workspace_id).await.map_err(refused("commit database transaction"))?;
    Ok(pb::CommitResponse { state: query_wire::tx_state(st).into(), ..Default::default() })
}

pub(super) async fn rollback(db: Arc<Database>, req: pb::RollbackRequest) -> RpcResult<pb::RollbackResponse> {
    let st = db.rollback(&req.session_id, &req.workspace_id).await.map_err(refused("roll back database transaction"))?;
    Ok(pb::RollbackResponse { state: query_wire::tx_state(st).into(), ..Default::default() })
}
