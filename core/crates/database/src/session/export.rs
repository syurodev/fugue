//! Session-side execution of `ExportResult` with a read-only transaction wrapper.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::export::{check_export, resolve_export_path, BlockingExportWriter, ExportFormat, ExportFormatter, ExportInput, ExportOutput};
use crate::model::Engine;
use crate::pg::export_stream::NextExportRow;
use crate::pg::query::PgRowReader;
use crate::service::Database;
use crate::session::actor::SessionActor;
use crate::session::browse::err_untrusted;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::export_ro::{enter_read_only, err_canceled, err_lost, exit_read_only, stmt_to_error};
use crate::session::{session_not_found, session_unimplemented, SessionCmd, MAX_SQL_BYTES};

pub(super) struct ExportJob {
    pub(super) format: ExportFormat,
    pub(super) omit_header: bool,
    pub(super) sql: String,
    pub(super) table: Vec<String>,
    pub(super) target: crate::export::ExportTarget,
    pub(super) overwrite: bool,
    pub(super) caller_cancel: CancellationToken,
    pub(super) reply: oneshot::Sender<Result<ExportOutput, Error>>,
}

fn err_too_large_cell() -> Error {
    Error::new(Code::DatabaseExportTooLarge, "a cell is larger than 16 MiB")
}

fn err_too_large_row() -> Error {
    Error::new(Code::DatabaseExportTooLarge, "a row is larger than 64 MiB")
}

struct StreamCtx<'a, 'b> {
    ctrl: &'a mut RunControl<'b>,
    target: &'a CancelTarget,
    pw: &'a [u8],
    formatter: &'a mut ExportFormatter,
    writer: &'a BlockingExportWriter,
}

async fn stream_export(actor: &mut SessionActor, ctx: &mut StreamCtx<'_, '_>, sql: &str) -> Result<(), Error> {
    let start_fut = PgRowReader::start(&mut actor.stream, &mut actor.state, sql, &[], ctx.pw);
    let mut reader = match drive_io(
        ctx.target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        ctx.ctrl,
        start_fut,
        true,
        CancelPolicy::WireCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(r)) => r,
        DriveOutcome::Done(Err((Some(stmt_err), _))) => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(stmt_to_error(stmt_err));
        }
        DriveOutcome::Done(Err((None, _))) | DriveOutcome::TimedOut => {
            actor.closing = true;
            actor.socket_dead = true;
            return Err(err_lost());
        }
        DriveOutcome::CanceledBeforeStart => return Err(err_canceled()),
    };

    let outcome = stream_rows(actor, ctx, &mut reader).await;
    if outcome.is_err() && !reader.done && !actor.socket_dead && !actor.closing {
        ctx.ctrl.trigger_wire_cancel(ctx.target);
        let drain_fut = reader.drain_to_ready(&mut actor.stream, &mut actor.state, ctx.pw);
        match drive_io(
            ctx.target,
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            ctx.ctrl,
            drain_fut,
            false,
            CancelPolicy::IgnoreCallerCancel,
        )
        .await
        {
            DriveOutcome::Done(Ok(())) => {}
            DriveOutcome::Done(Err(_)) | DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => {
                actor.closing = true;
                actor.socket_dead = true;
            }
        }
    }
    actor.tx_state.update_status(actor.state.tx_status);
    outcome
}

async fn send_chunk_interruptible(actor: &mut SessionActor, ctx: &mut StreamCtx<'_, '_>, chunk: Vec<u8>) -> Result<(), Error> {
    let send_fut = ctx.writer.send_chunk(chunk);
    match drive_io(
        ctx.target,
        &mut actor.cmd_rx,
        &actor.lease,
        &mut actor.close_acks,
        &mut actor.closing,
        ctx.ctrl,
        send_fut,
        false,
        CancelPolicy::WireCancel,
    )
    .await
    {
        DriveOutcome::Done(Ok(())) => Ok(()),
        DriveOutcome::Done(Err(err)) => Err(err),
        DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => Err(err_canceled()),
    }
}

async fn stream_rows(actor: &mut SessionActor, ctx: &mut StreamCtx<'_, '_>, reader: &mut PgRowReader) -> Result<(), Error> {
    if let Some(err) = reader.error.take() {
        return Err(stmt_to_error(err));
    }
    if reader.has_row_desc {
        ctx.formatter.header(&reader.columns)?;
    } else {
        return Err(Error::new(Code::DatabaseExportInvalid, "the export statement returned no columns"));
    }
    loop {
        if ctx.ctrl.canceled {
            return Err(err_canceled());
        }
        let next_fut = reader.next_export_row(&mut actor.stream, &mut actor.state, ctx.pw);
        let row = match drive_io(
            ctx.target,
            &mut actor.cmd_rx,
            &actor.lease,
            &mut actor.close_acks,
            &mut actor.closing,
            ctx.ctrl,
            next_fut,
            false,
            CancelPolicy::WireCancel,
        )
        .await
        {
            DriveOutcome::Done(Ok(r)) => r,
            DriveOutcome::Done(Err(_)) | DriveOutcome::TimedOut => {
                actor.closing = true;
                actor.socket_dead = true;
                return Err(err_lost());
            }
            DriveOutcome::CanceledBeforeStart => return Err(err_canceled()),
        };
        match row {
            NextExportRow::Row(cells) => {
                ctx.formatter.row(&cells)?;
                if let Some(chunk) = ctx.formatter.take_chunk() {
                    send_chunk_interruptible(actor, ctx, chunk).await?;
                }
            }
            NextExportRow::CellTooLarge => return Err(err_too_large_cell()),
            NextExportRow::RowTooLarge => return Err(err_too_large_row()),
            NextExportRow::End => break,
        }
    }
    if let Some(err) = reader.error.take() {
        return Err(stmt_to_error(err));
    }
    if ctx.ctrl.canceled {
        return Err(err_canceled());
    }
    ctx.formatter.footer()?;
    if let Some(rem) = ctx.formatter.drain_remaining() {
        send_chunk_interruptible(actor, ctx, rem).await?;
    }
    Ok(())
}

pub(super) async fn run_export(actor: &mut SessionActor, db: &Arc<Database>, job: ExportJob, canceled_during_close: bool) {
    let reply = job.reply;
    if actor.socket_dead {
        let _ = reply.send(Err(err_lost()));
        return;
    }
    if canceled_during_close || job.caller_cancel.is_cancelled() {
        let _ = reply.send(Err(err_canceled()));
        return;
    }
    if !actor.state.is_trusted() {
        let _ = reply.send(Err(err_untrusted()));
        return;
    }
    let tmp_id = match db.new_id("create an export id") {
        Ok(id) => id,
        Err(err) => {
            let _ = reply.send(Err(err));
            return;
        }
    };
    let pw = actor.lease.handle().password().unwrap_or_default();
    let cancel_target = CancelTarget::from_actor(actor);
    let mut ctrl = RunControl::new(&job.caller_cancel);

    let wrap = match enter_read_only(actor, &mut ctrl, &cancel_target, &pw).await {
        Ok(w) => w,
        Err(err) => {
            if !ctrl.await_pending_cancel().await {
                actor.closing = true;
            }
            let _ = reply.send(Err(err));
            return;
        }
    };

    let writer = match BlockingExportWriter::start(
        job.target,
        tmp_id,
        job.overwrite,
        #[cfg(test)]
        db.fail_export_write.swap(false, std::sync::atomic::Ordering::AcqRel),
    )
    .await
    {
        Ok(w) => w,
        Err(err) => {
            exit_read_only(actor, &mut ctrl, &pw, wrap).await;
            let _ = reply.send(Err(err));
            return;
        }
    };

    let mut formatter = ExportFormatter::new(job.format, job.omit_header, job.table);
    let stream_res = {
        let mut ctx = StreamCtx { ctrl: &mut ctrl, target: &cancel_target, pw: &pw, formatter: &mut formatter, writer: &writer };
        stream_export(actor, &mut ctx, &job.sql).await
    };
    let final_res = match stream_res {
        Ok(()) => writer.finish().await.map(|()| ExportOutput { rows: formatter.rows(), bytes: formatter.bytes() }),
        Err(err) => {
            writer.abort().await;
            Err(err)
        }
    };
    exit_read_only(actor, &mut ctrl, &pw, wrap).await;
    let _ = reply.send(final_res);
}

impl Database {
    /// Streams a single read statement on the session's dedicated PostgreSQL connection into the
    /// file named by a one-time export grant (no 50,000-row cap, no history entry).
    pub async fn export_result(self: &Arc<Self>, input: ExportInput) -> Result<ExportOutput, Error> {
        self.require_open()?;
        let _epoch = self.require_unlocked()?;
        if input.sql.len() > MAX_SQL_BYTES {
            return Err(Error::new(Code::DatabaseSQLTooLarge, "the SQL is too large"));
        }
        self.reclaim_session(&input.session_id, &input.workspace_id, &input.owner).await;
        let (handle, conn) = self.resolve_session(&input.session_id, &input.workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL export is not yet implemented"));
        }
        let (stmt_sql, table) = check_export(&input)?;
        let grant =
            self.grants.take_matching(&input.grant_token, &input.owner, &input.session_id, &input.workspace_id, self.parts.clock.now())?;
        let path = grant.path;
        let target = tokio::task::spawn_blocking(move || resolve_export_path(&path))
            .await
            .map_err(|_| Error::new(Code::Internal, "check the export path"))??;
        if (target.exists && !input.overwrite) || (input.overwrite && !grant.overwrite_allowed) {
            let msg = if input.overwrite { "the save dialog did not confirm replacing a file" } else { "the export file exists" };
            return Err(Error::new(Code::DatabaseExportExists, msg));
        }

        let caller_cancel = CancellationToken::new();
        let _drop_guard = caller_cancel.clone().drop_guard();
        let (reply_tx, reply_rx) = oneshot::channel();
        let cmd = SessionCmd::ExportResult {
            format: input.format,
            omit_header: input.omit_header,
            sql: stmt_sql,
            table,
            target,
            overwrite: input.overwrite,
            caller_cancel,
            reply: reply_tx,
        };
        if handle.tx.send(cmd).is_err() {
            return Err(session_not_found());
        }
        reply_rx.await.map_err(|_| session_not_found())?
    }
}
