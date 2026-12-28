//! The writes of one append inside the caller's transaction.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};

use crate::error::{sql, Refusal};
use crate::metadata::EventMetadata;
use crate::payload;
use crate::project;
use crate::read;
use crate::statement;
use crate::store::Context;
use crate::types::{Appended, Event};
use crate::writer::Pending;

/// The payloads written for an event.
#[derive(Default)]
pub(crate) struct Sealed {
    pub(crate) payload: String,
    pub(crate) title: String,
    pub(crate) content: String,
    pub(crate) raw: String,
}

pub(crate) const ADVANCE: &str = "UPDATE vendor_sessions SET last_sequence = last_sequence + 1, updated_at = COALESCE(?, updated_at)
     WHERE session_id = ? AND last_sequence = ? AND (state <> 'closed' OR ?)";
pub(crate) const STORED_STATE: &str = "SELECT state FROM vendor_sessions WHERE session_id=?";
pub(crate) const PURGE_BARRIER: &str = "SELECT EXISTS(SELECT 1 FROM vendor_purges WHERE session_id=?)";
pub(crate) const INSERT_EVENT: &str = "INSERT INTO vendor_events(session_id,sequence,event_type,recorded_at,payload_id,metadata)
     VALUES (?,?,?,?,?,?)";

pub(crate) fn apply(conn: &Connection, context: &Context, request: &Pending) -> Result<Appended, Error> {
    let session = request.session_id.as_str();
    let now = context.now();
    let mut done = Appended { sequence: request.expected, items: Vec::new() };
    for event in &request.events {
        advance(conn, session, done.sequence, (!event.quiet).then_some(now.as_str()), project::resumes(event))?;
        done.sequence += 1;
        write_rows(conn, context, session, done.sequence, event, &now)?;
        if let Some(item) = event.item.as_ref().filter(|_| request.rows) {
            done.items.push(read::item(conn, session, &item.id)?);
        }
    }
    Ok(done)
}

fn advance(conn: &Connection, session: &str, expected: i64, now: Option<&str>, reopens: bool) -> Result<(), Error> {
    let changed = statement::execute(conn, ADVANCE, params![now, session, expected, reopens]).map_err(sql("advance the sequence"))?;
    if changed == 1 {
        return Ok(());
    }
    reject_purged(conn, session)?;
    Err(missed_update(conn, session)?)
}

/// Why a guarded session update touched no row, so that callers retry only a real conflict.
pub(crate) fn missed_update(conn: &Connection, session: &str) -> Result<Error, Error> {
    let state: Option<String> =
        statement::query_row(conn, STORED_STATE, [session], |row| row.get(0)).optional().map_err(sql("classify the update"))?;
    Ok(match state.as_deref() {
        None => Refusal::SessionNotFound,
        Some("closed") => Refusal::SessionClosed,
        Some(_) => Refusal::SequenceConflict,
    }
    .error())
}

pub(crate) fn reject_purged(conn: &Connection, session: &str) -> Result<(), Error> {
    let purged: bool = statement::query_row(conn, PURGE_BARRIER, [session], |row| row.get(0)).map_err(sql("read the purge barrier"))?;
    if purged {
        return Err(Refusal::Purged.error());
    }
    Ok(())
}

fn write_rows(conn: &Connection, context: &Context, session: &str, sequence: i64, event: &Event, now: &str) -> Result<(), Error> {
    reject_purged(conn, session)?;
    // A resume moves a closed row to starting before anything is sealed: the row accepts no other
    // write while closed, the payload count included. Go seals first and fails such a resume.
    if project::resumes(event) {
        project::project_state(conn, context, session, event, now)?;
    }
    let write = |kind, data: Option<&[u8]>| match data {
        Some(data) => payload::write(conn, context, session, kind, data, now),
        None => Ok(String::new()),
    };
    let title = Some(event.title.reveal().as_bytes()).filter(|title| !title.is_empty());
    let item = event.item.as_ref();
    // The order Go writes them in.
    let sealed = Sealed {
        payload: write("event", event.payload.as_ref().map(|data| data.reveal().as_slice()))?,
        title: write("title", title)?,
        content: write("content", item.and_then(|item| item.content.as_ref()).map(|data| data.reveal().as_slice()))?,
        raw: write("raw", item.and_then(|item| item.raw.as_ref()).map(|data| data.reveal().as_slice()))?,
    };
    statement::execute(
        conn,
        INSERT_EVENT,
        params![session, sequence, event.kind, now, nullable(&sealed.payload), event_metadata(event, &sealed).to_json()?],
    )
    .map_err(sql("append the event"))?;
    project::project(conn, context, session, sequence, event, &sealed, now)
}

fn event_metadata(event: &Event, sealed: &Sealed) -> EventMetadata {
    let item = event.item.as_ref();
    EventMetadata {
        content_id: sealed.content.clone(),
        raw_id: sealed.raw.clone(),
        item_id: item.map(|item| item.id.clone()).unwrap_or_default(),
        state: event.state.clone(),
        waiting_reason: event.waiting_reason.clone(),
        turn_id: event.turn_id.clone(),
        turn_origin: event.turn_origin.clone(),
        outcome: event.outcome.clone(),
        failure_code: event.failure_code.clone(),
        stop_proof: event.stop_proof.clone(),
        item_kind: item.map(|item| item.kind.clone()).unwrap_or_default(),
        item_turn_id: item.map(|item| item.turn_id.clone()).unwrap_or_default(),
        item_revision: item.map_or(0, |item| item.revision.wrapping_add(1)),
        item_metadata: item.map(|item| item.metadata.clone()),
    }
}

/// An empty identifier is stored as NULL.
pub(crate) fn nullable(value: &str) -> Option<&str> {
    Some(value).filter(|value| !value.is_empty())
}
