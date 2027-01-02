//! Portal and transaction helpers for `fake_pg_ext`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtCol, ExtConfig, ExtObserved, ExtSsl};
use super::fake_pg_ext_actions::{send_data_row, send_error, send_notice, send_row_desc, write_frame};

#[derive(Clone)]
pub(crate) enum ExtAction {
    Rows {
        cols: Vec<ExtCol>,
        rows: Vec<Vec<Option<Vec<u8>>>>,
        notices: Vec<(String, String)>,
        tag: String,
    },
    Portal {
        cols: Vec<ExtCol>,
        rows: Vec<Vec<Option<Vec<u8>>>>,
        notices: Vec<(String, String)>,
        tag: String,
        error_at_row: Option<(usize, String, String)>,
        wait_cancel_at_row: Option<usize>,
    },
    HugeCell {
        oid: u32,
        prefix: Vec<u8>,
        total_bytes: usize,
        fill: u8,
    },
    ManyRows {
        oid: u32,
        count: usize,
        cell_len: usize,
        fill: u8,
    },
    SetParam {
        name: String,
        value: String,
    },
    CopyIn,
    CopyInEarlyError,
    CopyOut {
        data_bytes: usize,
    },
    CopyBoth,
    Error {
        sqlstate: String,
        message: String,
        position: u32,
    },
    FatalErrorDrop {
        sqlstate: String,
        message: String,
    },
    WaitCancel,
    WaitCancelThenOk,
    HangForever,
    DropSocket,
    OversizedRowFrame {
        total_bytes: usize,
    },
    OversizedNotice,
}

#[derive(Default)]
pub(crate) struct ExtFaults {
    pub(crate) close_error: Option<(String, String)>,
    pub(crate) hang_on_close: bool,
    pub(crate) ignore_max_rows: bool,
    pub(crate) notice_on_first_batch: Option<String>,
    pub(crate) pause_before_execute: Option<(usize, Arc<Notify>, Arc<Notify>)>,
    pub(crate) pause_on_close: Option<(Arc<Notify>, Arc<Notify>)>,
    pub(crate) allow_catalog_tx: bool,
}

impl ExtConfig {
    pub(crate) fn new(handler: impl Fn(&str) -> ExtAction + Send + Sync + 'static) -> Self {
        Self {
            ssl: ExtSsl::Plain,
            md5_auth: None,
            client_encoding: "UTF8".to_owned(),
            standard_conforming_strings: "on".to_owned(),
            cancel_hold: Duration::ZERO,
            handler: Arc::new(handler),
            query_started: None,
            cancel_seen: None,
            cancel_closed: None,
            terminate_seen: None,
            hang_after_n_conns: None,
            startup_seen: None,
            release_startup: None,
            batch_pause_at: None,
            faults: ExtFaults::default(),
        }
    }
}

pub(super) struct PortalState {
    pub(super) rows: Vec<Vec<Option<Vec<u8>>>>,
    pub(super) notices: Vec<(String, String)>,
    pub(super) tag: String,
    pub(super) cursor: usize,
    pub(super) error_at_row: Option<(usize, String, String)>,
    pub(super) wait_cancel_at_row: Option<usize>,
}

pub(super) enum DescribeOut {
    Portal(PortalState),
    Deferred(ExtAction),
}

pub(super) async fn describe_action<S: AsyncWrite + Unpin>(s: &mut S, action: ExtAction) -> std::io::Result<DescribeOut> {
    match action {
        ExtAction::Rows { cols, rows, notices, tag } if !cols.is_empty() => {
            send_row_desc(s, &cols).await?;
            Ok(DescribeOut::Portal(PortalState { rows, notices, tag, cursor: 0, error_at_row: None, wait_cancel_at_row: None }))
        }
        ExtAction::Portal { cols, rows, notices, tag, error_at_row, wait_cancel_at_row } => {
            send_row_desc(s, &cols).await?;
            Ok(DescribeOut::Portal(PortalState { rows, notices, tag, cursor: 0, error_at_row, wait_cancel_at_row }))
        }
        ExtAction::ManyRows { oid, count, cell_len, fill } => {
            send_row_desc(s, &[ExtCol { name: "v".to_owned(), oid }]).await?;
            let data = vec![fill; cell_len];
            let rows = (0..count).map(|_| vec![Some(data.clone())]).collect();
            Ok(DescribeOut::Portal(PortalState {
                rows,
                notices: Vec::new(),
                tag: format!("SELECT {count}"),
                cursor: 0,
                error_at_row: None,
                wait_cancel_at_row: None,
            }))
        }
        other => {
            write_frame(s, b'n', &[]).await?;
            Ok(DescribeOut::Deferred(other))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exec_portal_batch<S: AsyncWrite + Unpin>(
    s: &mut S,
    p: &mut PortalState,
    max_rows: i32,
    obs: &Arc<Mutex<ExtObserved>>,
    cn: &Arc<Notify>,
    tx_status: &mut u8,
    batch_pause_at: Option<&(usize, Arc<Notify>, Arc<Notify>)>,
    faults: &ExtFaults,
) -> std::io::Result<bool> {
    if p.cursor == 0 {
        if let Some(msg) = &faults.notice_on_first_batch {
            send_notice(s, "NOTICE", msg).await?;
        }
    }
    let limit = if max_rows <= 0 || faults.ignore_max_rows { usize::MAX } else { usize::try_from(max_rows).unwrap_or(usize::MAX) };
    let mut sent = 0usize;
    while p.cursor < p.rows.len() && sent < limit {
        if let Some((pause_at, seen, release)) = batch_pause_at {
            if p.cursor == *pause_at {
                let wait = release.notified();
                tokio::pin!(wait);
                wait.as_mut().enable();
                seen.notify_waiters();
                wait.await;
            }
        }
        if let Some((err_at, ref state, ref msg)) = p.error_at_row {
            if p.cursor == err_at {
                if *tx_status == b'T' {
                    *tx_status = b'E';
                }
                send_error(s, state, msg, 0).await?;
                return Ok(true);
            }
        }
        if let Some(wait_at) = p.wait_cancel_at_row {
            if p.cursor == wait_at {
                let wait = cn.notified();
                tokio::pin!(wait);
                wait.as_mut().enable();
                wait.await;
                if *tx_status == b'T' {
                    *tx_status = b'E';
                }
                send_error(s, "57014", "canceling statement due to user request", 0).await?;
                return Ok(true);
            }
        }
        send_data_row(s, &p.rows[p.cursor]).await?;
        p.cursor += 1;
        sent += 1;
    }
    if p.cursor < p.rows.len() {
        obs.lock().unwrap().saw_portal_suspended = true;
        write_frame(s, b's', &[]).await?;
        Ok(false)
    } else {
        for (sev, msg) in p.notices.drain(..) {
            send_notice(s, &sev, &msg).await?;
        }
        let mut cbody = p.tag.clone().into_bytes();
        cbody.push(0);
        write_frame(s, b'C', &cbody).await?;
        s.flush().await?;
        Ok(true)
    }
}

pub(super) async fn handle_tx_command<S: AsyncWrite + Unpin>(
    s: &mut S,
    sql: &str,
    action: &ExtAction,
    tx_status: &mut u8,
) -> std::io::Result<bool> {
    if !matches!(action, ExtAction::Rows { cols, .. } if cols.is_empty()) {
        return Ok(false);
    }
    let upper = sql.trim().to_ascii_uppercase();
    if upper == "BEGIN" || upper.starts_with("BEGIN ") {
        *tx_status = b'T';
        write_frame(s, b'C', b"BEGIN\0").await?;
        return Ok(true);
    }
    if upper == "COMMIT" {
        if *tx_status == b'E' {
            *tx_status = b'I';
            write_frame(s, b'C', b"ROLLBACK\0").await?;
        } else {
            *tx_status = b'I';
            write_frame(s, b'C', b"COMMIT\0").await?;
        }
        return Ok(true);
    }
    if upper == "ROLLBACK" {
        *tx_status = b'I';
        write_frame(s, b'C', b"ROLLBACK\0").await?;
        return Ok(true);
    }
    if upper.starts_with("SAVEPOINT ") {
        if *tx_status == b'E' {
            send_error(s, "25P02", "current transaction is aborted", 0).await?;
        } else {
            write_frame(s, b'C', b"SAVEPOINT\0").await?;
        }
        return Ok(true);
    }
    if upper.starts_with("ROLLBACK TO SAVEPOINT ") {
        if *tx_status == b'E' {
            *tx_status = b'T';
        }
        write_frame(s, b'C', b"ROLLBACK\0").await?;
        return Ok(true);
    }
    if upper.starts_with("RELEASE SAVEPOINT ") {
        if *tx_status == b'E' {
            send_error(s, "25P02", "current transaction is aborted", 0).await?;
        } else {
            write_frame(s, b'C', b"RELEASE\0").await?;
        }
        return Ok(true);
    }
    if upper == "SET TRANSACTION READ ONLY" || upper == "SET LOCAL BYTEA_OUTPUT = 'HEX'" {
        if *tx_status == b'E' {
            send_error(s, "25P02", "current transaction is aborted", 0).await?;
        } else {
            write_frame(s, b'C', b"SET\0").await?;
        }
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn parse_bind_message(mut rest: &[u8]) -> (Vec<i16>, Vec<Option<Vec<u8>>>, Vec<i16>) {
    if rest.len() < 2 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let nf = u16::from_be_bytes([rest[0], rest[1]]) as usize;
    rest = &rest[2..];
    let pfmt: Vec<i16> = (0..nf).filter_map(|i| rest.get(i * 2..i * 2 + 2).map(|b| i16::from_be_bytes([b[0], b[1]]))).collect();
    rest = rest.get(nf * 2..).unwrap_or(&[]);
    if rest.len() < 2 {
        return (pfmt, Vec::new(), Vec::new());
    }
    let np = u16::from_be_bytes([rest[0], rest[1]]) as usize;
    rest = &rest[2..];
    let mut params = Vec::with_capacity(np);
    for _ in 0..np {
        if rest.len() < 4 {
            return (pfmt, params, Vec::new());
        }
        let plen = i32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        rest = &rest[4..];
        if plen < 0 {
            params.push(None);
        } else {
            let n = plen as usize;
            let val = rest.get(..n).map(<[u8]>::to_vec);
            rest = rest.get(n..).unwrap_or(&[]);
            params.push(val);
        }
    }
    if rest.len() < 2 {
        return (pfmt, params, Vec::new());
    }
    let nr = u16::from_be_bytes([rest[0], rest[1]]) as usize;
    rest = &rest[2..];
    let rfmt = (0..nr).filter_map(|i| rest.get(i * 2..i * 2 + 2).map(|b| i16::from_be_bytes([b[0], b[1]]))).collect();
    (pfmt, params, rfmt)
}
