//! The session, turn and transcript rows an event updates.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};

use crate::append::{nullable, Sealed};
use crate::changes::{self, ChangeKind};
use crate::error::{invalid, sql, Refusal};
use crate::statement;
use crate::store::Context;
use crate::types::{Event, Item};

pub(crate) const INSERT_TURN: &str = "INSERT INTO vendor_turns(session_id,turn_id,origin,created_at) VALUES (?,?,?,?)";
pub(crate) const INSERT_ITEM: &str = "INSERT INTO vendor_transcript_items(
                     session_id,item_id,turn_id,kind,sequence,revision,created_at,updated_at,
                     payload_id,raw_payload_id,metadata)
                 VALUES (?,?,?,?,?,1,?,?,?,?,?)";
pub(crate) const END_TURN: &str =
    "UPDATE vendor_turns SET outcome=?,failure_code=?,ended_at=? WHERE session_id=? AND turn_id=? AND outcome=''";
pub(crate) const UPDATE_ITEM: &str = "UPDATE vendor_transcript_items
             SET metadata=?,revision=revision+1,updated_at=?,
                 payload_id=COALESCE(?,payload_id),raw_payload_id=COALESCE(?,raw_payload_id)
             WHERE session_id=? AND item_id=? AND kind=? AND revision=? AND revision<9223372036854775807";
/// The stored row of an item does not change its place (a trigger of the schema), so a move takes it out and puts it
/// back in the same transaction.
pub(crate) const TAKE_ITEM: &str = "DELETE FROM vendor_transcript_items WHERE session_id=? AND item_id=? AND kind=?
             AND revision=? AND revision<9223372036854775807 RETURNING created_at,payload_id,raw_payload_id";
pub(crate) const PUT_ITEM: &str = "INSERT INTO vendor_transcript_items(
                     session_id,item_id,turn_id,kind,sequence,revision,created_at,updated_at,
                     payload_id,raw_payload_id,metadata)
                 VALUES (?,?,?,?,?,?+1,?,?,?,?,?)";
pub(crate) const STORED_ITEM: &str = "SELECT 1 FROM vendor_transcript_items WHERE session_id=? AND item_id=?";
pub(crate) const PROJECT_COLUMNS: &str = "UPDATE vendor_sessions SET
             process_pid=CASE WHEN ?1>0 THEN ?1 ELSE process_pid END,
             process_start_token=CASE WHEN ?1>0 THEN ?2 ELSE process_start_token END,
             process_scope_unit=CASE WHEN ?1>0 THEN ?3 ELSE process_scope_unit END,
             resume_handle=CASE WHEN ?4<>'' THEN ?4 ELSE resume_handle END,
             close_reason=CASE WHEN ?5<>'' THEN ?5 ELSE close_reason END,
             permission_mode=CASE WHEN ?6<>'' THEN ?6 ELSE permission_mode END,
             model=COALESCE(?7,model),
             effort=COALESCE(?8,effort),
             title_payload_id=CASE WHEN ?9<>'' THEN ?9 ELSE title_payload_id END
         WHERE session_id=?10";
pub(crate) const PROJECT_STATE: &str = "UPDATE vendor_sessions SET state=?1,waiting_reason=?2,stop_proof=?3,
             close_reason=CASE WHEN ?1='closed' THEN close_reason ELSE '' END WHERE session_id=?4";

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
            statement::execute(conn, INSERT_TURN, params![session, event.turn_id, origin, now]).map_err(sql("open the turn"))?;
            Ok(())
        }
        "VendorTurnEnded" => end_turn(conn, session, event, now),
        "TranscriptItemRecorded" | "TranscriptItemUpdated" => {
            let item = event.item.as_ref().ok_or_else(|| invalid("item required"))?;
            if event.moves {
                return move_item(conn, session, sequence, item, now);
            }
            if event.kind == "TranscriptItemUpdated" {
                return update_item(conn, session, item, sealed, now);
            }
            statement::execute(
                conn,
                INSERT_ITEM,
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
    let ended = statement::execute(conn, END_TURN, params![event.outcome, event.failure_code, now, session, event.turn_id])
        .map_err(sql("end the turn"))?;
    if ended != 1 {
        return Err(Refusal::TurnNotOpen.error());
    }
    Ok(())
}

fn update_item(conn: &Connection, session: &str, item: &Item, sealed: &Sealed, now: &str) -> Result<(), Error> {
    let updated = statement::execute(
        conn,
        UPDATE_ITEM,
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
    Err(missed_item(conn, session, item)?)
}

/// Gives the item the place of the event at `sequence`, keeping its content and the time it was made.
fn move_item(conn: &Connection, session: &str, sequence: i64, item: &Item, now: &str) -> Result<(), Error> {
    let taken = statement::query_row(conn, TAKE_ITEM, params![session, item.id, item.kind, item.revision], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<String>>(2)?))
    })
    .optional()
    .map_err(sql("take the item"))?;
    let Some((made, content, raw)) = taken else { return Err(missed_item(conn, session, item)?) };
    let metadata = item.metadata.to_json()?;
    let values = params![session, item.id, item.turn_id, item.kind, sequence, item.revision, made, now, content, raw, metadata];
    statement::execute(conn, PUT_ITEM, values).map_err(sql("put the item back"))?;
    Ok(())
}

/// Why a guarded write of an item touched no row.
fn missed_item(conn: &Connection, session: &str, item: &Item) -> Result<Error, Error> {
    // A missing item is not a stale revision or kind: only the latter is worth a retry.
    let stored = statement::query_row(conn, STORED_ITEM, [session, item.id.as_str()], |_| Ok(()))
        .optional()
        .map_err(sql("classify the item update"))?;
    Ok(match stored {
        None => Refusal::ItemNotFound,
        Some(()) => Refusal::SequenceConflict,
    }
    .error())
}

/// Whether the event starts a new process on the session.
pub(crate) fn resumes(event: &Event) -> bool {
    event.kind == "VendorSessionStateChanged" && event.state == "starting"
}

fn project_session(conn: &Connection, context: &Context, session: &str, event: &Event, sealed: &Sealed, now: &str) -> Result<(), Error> {
    if event.kind != "VendorSessionClosed" && event.state == "closed" {
        return Err(invalid("closure requires session close event"));
    }
    project_columns(conn, session, event, sealed)?;
    // A resume had its state written before its payloads.
    if resumes(event) {
        return Ok(());
    }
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
    statement::execute(
        conn,
        PROJECT_COLUMNS,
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

pub(crate) fn project_state(conn: &Connection, context: &Context, session: &str, event: &Event, now: &str) -> Result<(), Error> {
    if event.state.is_empty() {
        return Ok(());
    }
    statement::execute(conn, PROJECT_STATE, params![event.state, event.waiting_reason, event.stop_proof, session])
        .map_err(sql("project the session"))?;
    changes::record(conn, context, session, ChangeKind::StateChanged, &event.state, &event.waiting_reason, now)
}
