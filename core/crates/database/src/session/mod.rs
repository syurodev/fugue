//! Query session manager, public types, and constants (DB-11 to DB-15, Rules 1–11).
//!
//! Each session owns one dedicated connection inside its own task (`actor.rs`). A request never
//! owns the socket, so a dropped request future cannot leave the protocol half-read.

mod actor;
mod api;
pub(crate) mod browse;
pub(crate) mod cells;
mod control;
pub(crate) mod count;
mod cursor;
mod cursor_batch;
mod export;
mod export_ro;
pub(crate) mod owner;
mod registry;
mod run;
mod run_stmt;
mod tx;
mod types;

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Error;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::model::Connection;
pub use browse::{BrowseInput, BrowseOutput, FkJump, BROWSE_ROW_CAP, MAX_FILTER_BYTES};
use cells::CellStore;
pub use cells::{MAX_FETCH_CELL_BYTES, MAX_SERVICE_CELL_BYTES, MAX_SESSION_CELL_BYTES};
pub(crate) use count::Counts;
pub use count::{CountInput, CountOutput, MAX_COUNTS_PER_CONNECTION};
pub(crate) use registry::Sessions;
pub use types::*;

const TX_OPEN: u8 = 1;
const TX_FAILED: u8 = 2;
const TX_RUNNING: u8 = 4;

/// Lock-free snapshot of a session's transaction state for `TransactionState` (Rule 8).
pub(crate) struct TxAtomic(AtomicU8);

impl TxAtomic {
    pub(crate) fn new(tx_status: u8) -> Arc<Self> {
        Arc::new(Self(AtomicU8::new(tx_bits(tx_status))))
    }

    pub(crate) fn update_status(&self, tx_status: u8) {
        let bits = tx_bits(tx_status);
        let _ = self.0.try_update(Ordering::Release, Ordering::Acquire, |cur| Some((cur & TX_RUNNING) | bits));
    }

    pub(crate) fn set_running(&self, running: bool) {
        if running {
            self.0.fetch_or(TX_RUNNING, Ordering::Release);
        } else {
            self.0.fetch_and(!TX_RUNNING, Ordering::Release);
        }
    }

    pub(crate) fn snapshot(&self) -> TxState {
        let v = self.0.load(Ordering::Acquire);
        TxState { open: (v & TX_OPEN) != 0, failed: (v & TX_FAILED) != 0, running: (v & TX_RUNNING) != 0 }
    }
}

fn tx_bits(tx_status: u8) -> u8 {
    match tx_status {
        b'T' => TX_OPEN,
        b'E' => TX_OPEN | TX_FAILED,
        _ => 0,
    }
}

/// Optional browse-only execution overrides carried inside [`SessionCmd::RunQuery`].
#[derive(Default)]
pub(crate) struct RunExtra {
    pub(crate) require_trusted: bool,
    pub(crate) params: Vec<String>,
    pub(crate) history_sql: Option<String>,
}

pub(crate) enum SessionCmd {
    RunQuery {
        conn: Box<Connection>,
        page_rows: usize,
        acknowledged_warning: bool,
        sql: String,
        extra: RunExtra,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<RunOutput, Error>>,
    },
    FetchPage {
        query_id: String,
        page_rows: usize,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<QueryResult, Error>>,
    },
    ExportResult {
        format: crate::export::ExportFormat,
        omit_header: bool,
        sql: String,
        table: Vec<String>,
        target: crate::export::ExportTarget,
        overwrite: bool,
        caller_cancel: CancellationToken,
        reply: oneshot::Sender<Result<crate::export::ExportOutput, Error>>,
    },
    Commit {
        reply: oneshot::Sender<Result<TxState, Error>>,
    },
    Rollback {
        reply: oneshot::Sender<Result<TxState, Error>>,
    },
    CancelQuery {
        reply: oneshot::Sender<Result<bool, Error>>,
    },
    /// Sent when the owning host connection closes: stops any active command without closing the session.
    Orphan,
    Close {
        ack: Option<oneshot::Sender<()>>,
    },
}

#[derive(Clone)]
pub(crate) struct SessionHandle {
    pub(crate) conn_id: String,
    pub(crate) workspace_id: String,
    pub(crate) database: String,
    pub(crate) tx: mpsc::UnboundedSender<SessionCmd>,
    pub(crate) cells: Arc<Mutex<CellStore>>,
    pub(crate) tx_state: Arc<TxAtomic>,
    pub(crate) session_cancel: CancellationToken,
    /// Child of `session_cancel` rotated on orphan so disconnect cancels counts without poisoning reclaim.
    pub(crate) owner_cancel: CancellationToken,
}
