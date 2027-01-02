//! Typed `HostClient` wrappers for the table workbench RPCs (FUG-531).

use super::client::HostClient;
use super::database_schema::DbTableDescription;
use super::database_table::{DbBrowseRequest, DbBrowseResponse, DbCountResult, DbResult};
use super::error::LinkError;
use super::methods::{
    BROWSE_TABLE_RPC, CANCEL_QUERY_RPC, COUNT_ROWS_RPC, DB_CLOSE_SESSION_RPC, DESCRIBE_TABLE_RPC, FETCH_PAGE_RPC, OPEN_SESSION_RPC,
};
use super::pb::database as pb;

impl HostClient {
    pub(crate) async fn describe_db_table(
        &self,
        workspace_id: String,
        id: String,
        database: String,
        schema: String,
        table: String,
    ) -> Result<DbTableDescription, LinkError> {
        let request = pb::DescribeTableRequest { id, workspace_id, database, schema, table };
        self.unary(&DESCRIBE_TABLE_RPC, &request).await.map(DbTableDescription::from)
    }

    pub(crate) async fn open_db_session(&self, workspace_id: String, connection_id: String, database: String) -> Result<String, LinkError> {
        let request = pb::OpenSessionRequest { connection_id, workspace_id, database };
        Ok(self.unary(&OPEN_SESSION_RPC, &request).await?.session_id)
    }

    pub(crate) async fn close_db_session(&self, workspace_id: String, session_id: String) -> Result<(), LinkError> {
        let request = pb::CloseSessionRequest { session_id, workspace_id };
        self.unary(&DB_CLOSE_SESSION_RPC, &request).await.map(drop)
    }

    pub(crate) async fn browse_db_table(&self, workspace_id: String, req: DbBrowseRequest) -> Result<DbBrowseResponse, LinkError> {
        let request = pb::BrowseTableRequest {
            session_id: req.session_id,
            workspace_id,
            schema: req.schema,
            table: req.table,
            filter: req.filter,
            sort_column_index: req.sort_column_index,
            sort_desc: req.sort_desc,
            page_rows: req.page_rows,
            acknowledged_warning: req.acknowledged_warning,
            fk_jump: req.fk_jump.map(Into::into),
        };
        let response = self.unary_untimed(&BROWSE_TABLE_RPC, &request).await?;
        let result = response.result.map(DbResult::from).ok_or(LinkError::Protocol("the host answered without the browse result"))?;
        Ok(DbBrowseResponse {
            query_id: response.query_id,
            result,
            applied_filter: response.applied_filter,
            no_backslash_escapes: response.no_backslash_escapes,
        })
    }

    pub(crate) async fn fetch_db_page(
        &self,
        workspace_id: String,
        session_id: String,
        query_id: String,
        page_rows: u32,
    ) -> Result<DbResult, LinkError> {
        let request = pb::FetchPageRequest { session_id, workspace_id, query_id, page_rows };
        self.unary_untimed(&FETCH_PAGE_RPC, &request)
            .await?
            .result
            .map(DbResult::from)
            .ok_or(LinkError::Protocol("the host answered without the page result"))
    }

    pub(crate) async fn count_db_rows(
        &self,
        workspace_id: String,
        session_id: String,
        schema: String,
        table: String,
        filter: String,
    ) -> Result<DbCountResult, LinkError> {
        let request = pb::CountRowsRequest { session_id, workspace_id, schema, table, filter };
        let response = self.unary_untimed(&COUNT_ROWS_RPC, &request).await?;
        Ok(DbCountResult { rows: response.rows, error: response.error.map(Into::into) })
    }

    pub(crate) async fn cancel_db_query(&self, workspace_id: String, session_id: String) -> Result<bool, LinkError> {
        let request = pb::CancelQueryRequest { session_id, workspace_id };
        Ok(self.unary(&CANCEL_QUERY_RPC, &request).await?.canceled)
    }
}
