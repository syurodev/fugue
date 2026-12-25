//! The session, turn and transcript rows an event updates.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};

use crate::append::{nullable, Sealed};
use crate::changes::{self, ChangeKind};
use crate::error::{invalid, sql, Refusal};
use crate::store::Context;
use crate::types::{Event, Item};

pub(crate) fn project(
    conn: &Connection,
    context: &Context,
    session: &str,
    sequence: i64,
    event: &Event,
    sealed: &Sealed,
    now: &str,
) -> Result<(), Error> {
    project_session(conn, context, session, event, sealed, now)?;
    match event.kind.as_str() {
        "VendorTurnStarted" => {
            let origin = if event.turn_origin.is_empty() { "fugue" } else { &event.turn_origin };
            conn.execute(
                "INSERT INTO vendor_turns(session_id,turn_id,origin,created_at) VALUES (?,?,?,?)",
                params![session, event.turn_id, origin, now],
            )
            .map_err(sql("open the turn"))?;
            Ok(())
        }
        "VendorTurnEnded" => end_turn(conn, session, event, now),
        "TranscriptItemRecorded" | "TranscriptItemUpdated" => {
            let item = event.item.as_ref().ok_or_else(|| invalid("item required"))?;
            if event.kind == "TranscriptItemUpdated" {
                return update_item(conn, session, item, sealed, now);
            }
            conn.execute(
                "INSERT INTO vendor_transcript_items(
                     session_id,item_id,turn_id,kind,sequence,revision,created_at,updated_at,
                     payload_id,raw_payload_id,metadata)
                 VALUES (?,?,?,?,?,1,?,?,?,?,?)",
                params![
                    session,
                    item.id,
                    item.turn_id,
                    item.kind,
                    sequence,
                    now,
                    now,
                    nullable(&sealed.content),
                    nullable(&sealed.raw),
                    item.metadata.to_json()?
                ],
            )
            .map_err(sql("project the item"))?;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn end_turn(conn: &Connection, session: &str, event: &Event, now: &str) -> Result<(), Error> {
    let ended = conn
        .execute(
            "UPDATE vendor_turns SET outcome=?,failure_code=?,ended_at=? WHERE session_id=? AND turn_id=? AND outcome=''",
            params![event.outcome, event.failure_code, now, session, event.turn_id],
        )
        .map_err(sql("end the turn"))?;
    if ended != 1 {
        return Err(Refusal::TurnNotOpen.error());
    }
    Ok(())
}

fn update_item(conn: &Connection, session: &str, item: &Item, sealed: &Sealed, now: &str) -> Result<(), Error> {
    let updated = conn
        .execute(
            "UPDATE vendor_transcript_items
             SET metadata=?,revision=revision+1,updated_at=?,
                 payload_id=COALESCE(?,payload_id),raw_payload_id=COALESCE(?,raw_payload_id)
             WHERE session_id=? AND item_id=? AND kind=? AND revision=? AND revision<9223372036854775807",
            params![
                item.metadata.to_json()?,
                now,
                nullable(&sealed.content),
                nullable(&sealed.raw),
                session,
                item.id,
                item.kind,
                item.revision
            ],
        )
        .map_err(sql("update the item"))?;
    if updated == 1 {
        return Ok(());
    }
    // A missing item is not a stale revision or kind: only the latter is worth a retry.
    let stored = conn
        .query_row("SELECT 1 FROM vendor_transcript_items WHERE session_id=? AND item_id=?", [session, item.id.as_str()], |_| Ok(()))
        .optional()
        .map_err(sql("classify the item update"))?;
    Err(match stored {
        None => Refusal::ItemNotFound,
        Some(()) => Refusal::SequenceConflict,
    }
    .error())
}

fn project_session(conn: &Connection, context: &Context, session: &str, event: &Event, sealed: &Sealed, now: &str) -> Result<(), Error> {
    if event.kind != "VendorSessionClosed" && event.state == "closed" {
        return Err(invalid("closure requires session close event"));
    }
    // A resume moves a closed row to starting first: the row accepts no other write while closed.
    if event.kind == "VendorSessionStateChanged" && event.state == "starting" {
        project_state(conn, context, session, event, now)?;
        return project_columns(conn, session, event, sealed);
    }
    project_columns(conn, session, event, sealed)?;
    project_state(conn, context, session, event, now)
}

fn project_columns(conn: &Connection, session: &str, event: &Event, sealed: &Sealed) -> Result<(), Error> {
    let untouched = event.process_pid == 0
        && event.resume_handle.is_empty()
        && event.close_reason.is_empty()
        && event.permission_mode.is_empty()
        && event.title.is_empty()
        && event.model.is_none()
        && event.effort.is_none();
    if untouched {
        return Ok(());
    }
    conn.execute(
        "UPDATE vendor_sessions SET
             process_pid=CASE WHEN ?1>0 THEN ?1 ELSE process_pid END,
             process_start_token=CASE WHEN ?1>0 THEN ?2 ELSE process_start_token END,
             process_scope_unit=CASE WHEN ?1>0 THEN ?3 ELSE process_scope_unit END,
             resume_handle=CASE WHEN ?4<>'' THEN ?4 ELSE resume_handle END,
             close_reason=CASE WHEN ?5<>'' THEN ?5 ELSE close_reason END,
             permission_mode=CASE WHEN ?6<>'' THEN ?6 ELSE permission_mode END,
             model=COALESCE(?7,model),
             effort=COALESCE(?8,effort),
             title_payload_id=CASE WHEN ?9<>'' THEN ?9 ELSE title_payload_id END
         WHERE session_id=?10",
        params![
            event.process_pid,
            event.process_start_token,
            event.process_scope_unit,
            event.resume_handle,
            event.close_reason,
            event.permission_mode,
            event.model,
            event.effort,
            sealed.title,
            session
        ],
    )
    .map_err(sql("project the session"))?;
    Ok(())
}

fn project_state(conn: &Connection, context: &Context, session: &str, event: &Event, now: &str) -> Result<(), Error> {
    if event.state.is_empty() {
        return Ok(());
    }
    conn.execute(
        "UPDATE vendor_sessions SET state=?1,waiting_reason=?2,stop_proof=?3,
             close_reason=CASE WHEN ?1='closed' THEN close_reason ELSE '' END WHERE session_id=?4",
        params![event.state, event.waiting_reason, event.stop_proof, session],
    )
    .map_err(sql("project the session"))?;
    changes::record(conn, context, session, ChangeKind::StateChanged, &event.state, &event.waiting_reason, now)
}
