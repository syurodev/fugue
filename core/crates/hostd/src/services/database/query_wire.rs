//! Wire conversions for query session RPCs (`OpenSession` through `CountRows`).

use fugue_database::{
    BrowseOutput, CellData, CountOutput, DbValue, DbValueKind, ExportFormat, FkJump, QueryResult, ResultColumn, RunOutput, StatementError,
    StatementKind, TxState, MAX_RUN_RESPONSE_BYTES,
};
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::database::v1 as pb;
use fugue_rpc::encode_message;

fn value_kind(kind: DbValueKind) -> pb::DbValueKind {
    match kind {
        DbValueKind::Null => pb::DbValueKind::DB_VALUE_KIND_NULL,
        DbValueKind::Bool => pb::DbValueKind::DB_VALUE_KIND_BOOL,
        DbValueKind::Int => pb::DbValueKind::DB_VALUE_KIND_INT,
        DbValueKind::BigInt => pb::DbValueKind::DB_VALUE_KIND_BIG_INT,
        DbValueKind::Decimal => pb::DbValueKind::DB_VALUE_KIND_DECIMAL,
        DbValueKind::Float => pb::DbValueKind::DB_VALUE_KIND_FLOAT,
        DbValueKind::Text => pb::DbValueKind::DB_VALUE_KIND_TEXT,
        DbValueKind::Binary => pb::DbValueKind::DB_VALUE_KIND_BINARY,
        DbValueKind::Date => pb::DbValueKind::DB_VALUE_KIND_DATE,
        DbValueKind::Time => pb::DbValueKind::DB_VALUE_KIND_TIME,
        DbValueKind::Timestamp => pb::DbValueKind::DB_VALUE_KIND_TIMESTAMP,
        DbValueKind::Json => pb::DbValueKind::DB_VALUE_KIND_JSON,
        DbValueKind::Other => pb::DbValueKind::DB_VALUE_KIND_OTHER,
    }
}

fn statement_kind(kind: StatementKind) -> pb::DbStatementKind {
    match kind {
        StatementKind::Read => pb::DbStatementKind::DB_STATEMENT_KIND_READ,
        StatementKind::Write => pb::DbStatementKind::DB_STATEMENT_KIND_WRITE,
        StatementKind::Ddl => pb::DbStatementKind::DB_STATEMENT_KIND_DDL,
        StatementKind::Unknown => pb::DbStatementKind::DB_STATEMENT_KIND_UNKNOWN,
    }
}

fn db_value(v: DbValue) -> pb::DbValue {
    pb::DbValue {
        kind: value_kind(v.kind).into(),
        bool_value: v.bool_value,
        int_value: v.int_value,
        text: v.text,
        length: v.length,
        truncated: v.truncated,
        ..Default::default()
    }
}

fn result_column(c: ResultColumn) -> pb::DbResultColumn {
    pb::DbResultColumn {
        name: c.name,
        type_name: c.type_name,
        nullable: c.nullable,
        source_schema: c.source_schema,
        source_table: c.source_table,
        source_column: c.source_column,
        ..Default::default()
    }
}

fn statement_error(e: StatementError) -> pb::DbStatementError {
    pb::DbStatementError {
        error_code: e.error_code.as_str().to_owned(),
        sql_state: e.sql_state,
        message: e.message,
        position: e.position,
        ..Default::default()
    }
}

fn db_result(r: QueryResult) -> pb::DbResult {
    let mut out = pb::DbResult {
        index: r.index,
        kind: statement_kind(r.kind).into(),
        start_offset: r.start_offset,
        end_offset: r.end_offset,
        warnings: r.warnings,
        columns: r.columns.into_iter().map(result_column).collect(),
        rows: r
            .rows
            .into_iter()
            .map(|cells| pb::DbRow { cells: cells.into_iter().map(db_value).collect(), ..Default::default() })
            .collect(),
        has_more: r.has_more,
        cut: r.cut,
        rows_affected: r.rows_affected,
        has_rows_affected: r.has_rows_affected,
        duration_ms: r.duration_ms,
        notices: r.notices,
        ..Default::default()
    };
    if let Some(err) = r.error {
        *out.error.get_or_insert_default() = statement_error(err);
    }
    out
}

fn upper_bound_bytes(resp: &pb::RunQueryResponse) -> usize {
    let mut total = resp.query_id.len() + 64;
    for r in &resp.results {
        total = total.saturating_add(128);
        for c in &r.columns {
            total = total.saturating_add(c.name.len() + c.type_name.len() + 32);
        }
        for n in &r.notices {
            total = total.saturating_add(n.len() + 16);
        }
        for row in &r.rows {
            total = total.saturating_add(16);
            for cell in &row.cells {
                total = total.saturating_add(cell.text.len() + 48);
            }
        }
        if let Some(err) = r.error.as_option() {
            total = total.saturating_add(err.error_code.len() + err.sql_state.len() + err.message.len() + 48);
        }
    }
    total
}

/// Converts a `RunOutput` to protobuf and guarantees the encoded response stays strictly under
/// `24 MiB` (Rule 11), cutting trailing rows first, then columns and notices if needed.
pub(super) fn run_output(out: RunOutput) -> pb::RunQueryResponse {
    let mut resp =
        pb::RunQueryResponse { query_id: out.query_id, results: out.results.into_iter().map(db_result).collect(), ..Default::default() };
    if upper_bound_bytes(&resp) < MAX_RUN_RESPONSE_BYTES {
        return resp;
    }
    while encode_message(&resp).len() >= MAX_RUN_RESPONSE_BYTES {
        if let Some(res) = resp.results.iter_mut().rev().find(|r| !r.rows.is_empty()) {
            res.rows.pop();
            res.cut = true;
            continue;
        }
        if let Some(res) = resp.results.iter_mut().rev().find(|r| !r.columns.is_empty() || !r.notices.is_empty()) {
            res.columns.clear();
            res.notices.clear();
            res.cut = true;
            continue;
        }
        break;
    }
    resp
}

/// Converts a single `FetchPage` result and keeps its encoded size strictly under `24 MiB`.
pub(super) fn fetch_page_output(result: QueryResult) -> pb::FetchPageResponse {
    let res = db_result(result);
    let mut est = 128usize;
    for c in &res.columns {
        est = est.saturating_add(c.name.len() + c.type_name.len() + 32);
    }
    for n in &res.notices {
        est = est.saturating_add(n.len() + 16);
    }
    for row in &res.rows {
        est = est.saturating_add(16);
        for cell in &row.cells {
            est = est.saturating_add(cell.text.len() + 48);
        }
    }
    let mut resp = pb::FetchPageResponse { result: res.into(), ..Default::default() };
    if est < MAX_RUN_RESPONSE_BYTES {
        return resp;
    }
    while encode_message(&resp).len() >= MAX_RUN_RESPONSE_BYTES {
        let r = resp.result.get_or_insert_default();
        if r.rows.pop().is_some() {
            r.cut = true;
            continue;
        }
        if !r.columns.is_empty() || !r.notices.is_empty() {
            r.columns.clear();
            r.notices.clear();
            r.cut = true;
            continue;
        }
        break;
    }
    resp
}

pub(super) fn fetch_cell_output(cell: CellData) -> pb::FetchCellResponse {
    pb::FetchCellResponse {
        kind: value_kind(cell.kind).into(),
        data: cell.data,
        length: cell.length,
        truncated: cell.truncated,
        ..Default::default()
    }
}

pub(super) fn tx_state(st: TxState) -> pb::DbTransactionState {
    pb::DbTransactionState { open: st.open, failed: st.failed, running: st.running, ..Default::default() }
}

fn value_kind_from_pb(raw: Option<pb::DbValueKind>) -> Result<DbValueKind, Error> {
    let kind = match raw {
        Some(pb::DbValueKind::DB_VALUE_KIND_NULL) => DbValueKind::Null,
        Some(pb::DbValueKind::DB_VALUE_KIND_BOOL) => DbValueKind::Bool,
        Some(pb::DbValueKind::DB_VALUE_KIND_INT) => DbValueKind::Int,
        Some(pb::DbValueKind::DB_VALUE_KIND_BIG_INT) => DbValueKind::BigInt,
        Some(pb::DbValueKind::DB_VALUE_KIND_DECIMAL) => DbValueKind::Decimal,
        Some(pb::DbValueKind::DB_VALUE_KIND_FLOAT) => DbValueKind::Float,
        Some(pb::DbValueKind::DB_VALUE_KIND_TEXT) => DbValueKind::Text,
        Some(pb::DbValueKind::DB_VALUE_KIND_BINARY) => DbValueKind::Binary,
        Some(pb::DbValueKind::DB_VALUE_KIND_DATE) => DbValueKind::Date,
        Some(pb::DbValueKind::DB_VALUE_KIND_TIME) => DbValueKind::Time,
        Some(pb::DbValueKind::DB_VALUE_KIND_TIMESTAMP) => DbValueKind::Timestamp,
        Some(pb::DbValueKind::DB_VALUE_KIND_JSON) => DbValueKind::Json,
        Some(pb::DbValueKind::DB_VALUE_KIND_OTHER) => DbValueKind::Other,
        Some(pb::DbValueKind::DB_VALUE_KIND_UNSPECIFIED) | None => {
            return Err(Error::new(Code::InvalidArgument, "a key value has an unknown kind"));
        }
    };
    Ok(kind)
}

pub(super) fn fk_jump_from_pb(fk: pb::DbFkJump) -> Result<FkJump, Error> {
    let mut values = Vec::with_capacity(fk.values.len());
    for v in fk.values {
        values.push(DbValue {
            kind: value_kind_from_pb(v.kind.as_known())?,
            bool_value: v.bool_value,
            int_value: v.int_value,
            text: v.text,
            length: v.length,
            truncated: v.truncated,
        });
    }
    Ok(FkJump { source_schema: fk.source_schema, source_table: fk.source_table, foreign_key: fk.foreign_key, values })
}

fn result_est_bytes(res: &pb::DbResult) -> usize {
    let mut est = 128usize;
    for c in &res.columns {
        est = est.saturating_add(c.name.len() + c.type_name.len() + 32);
    }
    for n in &res.notices {
        est = est.saturating_add(n.len() + 16);
    }
    for row in &res.rows {
        est = est.saturating_add(16);
        for cell in &row.cells {
            est = est.saturating_add(cell.text.len() + 48);
        }
    }
    est
}

fn trim_single_result(res: &mut pb::DbResult) {
    if res.rows.pop().is_some() {
        res.cut = true;
    } else if !res.columns.is_empty() || !res.notices.is_empty() {
        res.columns.clear();
        res.notices.clear();
        res.cut = true;
    }
}

pub(super) fn browse_output(out: BrowseOutput) -> pb::BrowseTableResponse {
    let res = db_result(out.result);
    let est = result_est_bytes(&res).saturating_add(out.query_id.len() + out.applied_filter.len() + 64);
    let mut resp = pb::BrowseTableResponse {
        query_id: out.query_id,
        result: res.into(),
        applied_filter: out.applied_filter,
        no_backslash_escapes: out.no_backslash_escapes,
        ..Default::default()
    };
    if est < MAX_RUN_RESPONSE_BYTES {
        return resp;
    }
    while encode_message(&resp).len() >= MAX_RUN_RESPONSE_BYTES {
        let r = resp.result.get_or_insert_default();
        if r.rows.is_empty() && r.columns.is_empty() && r.notices.is_empty() {
            break;
        }
        trim_single_result(r);
    }
    resp
}

pub(super) fn count_output(out: CountOutput) -> pb::CountRowsResponse {
    let mut resp = pb::CountRowsResponse { rows: out.rows, ..Default::default() };
    if let Some(err) = out.error {
        *resp.error.get_or_insert_default() = statement_error(err);
    }
    resp
}

pub(super) fn export_format_from_pb(raw: Option<pb::DbExportFormat>) -> ExportFormat {
    match raw {
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_CSV) => ExportFormat::Csv,
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_TSV) => ExportFormat::Tsv,
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_JSON) => ExportFormat::Json,
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_MARKDOWN) => ExportFormat::Markdown,
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_SQL) => ExportFormat::Sql,
        Some(pb::DbExportFormat::DB_EXPORT_FORMAT_UNSPECIFIED) | None => ExportFormat::Unspecified,
    }
}
