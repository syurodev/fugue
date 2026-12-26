//! The durable `appstate` topic: a snapshot of every document with the journal sequence it
//! reflects, and catch-up from the journal. Events name what changed, never the document.
//!
//! Callers: the app state service.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::Store;
use futures::future::BoxFuture;
use jiff::Timestamp;
use serde::de::IgnoredAny;
use serde::Serialize;

use super::store;
use crate::events::{DurableTopic, Event};
use crate::services::gojson;

#[derive(Serialize)]
struct WindowChanged<'a> {
    window_id: &'a str,
    revision: u64,
}

#[derive(Serialize)]
struct PreferencesChanged {
    revision: u64,
}

fn marshal(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    gojson::marshal(value).map_err(|_| Error::new(Code::Internal, "marshal an app-state event"))
}

pub(super) fn payload(event: &str, window_id: &str, revision: u64) -> Vec<u8> {
    let payload = match event {
        store::PREFERENCES_PUT => marshal(&PreferencesChanged { revision }),
        _ => marshal(&WindowChanged { window_id, revision }),
    };
    // Plain strings and numbers always marshal.
    payload.unwrap_or_default()
}

/// A stored document as it goes into the snapshot. It was checked when it was written.
fn document(raw: &[u8]) -> Result<Vec<u8>, Error> {
    serde_json::from_slice::<IgnoredAny>(raw).map_err(|_| Error::new(Code::Internal, "marshal the app-state snapshot"))?;
    Ok(gojson::compact(raw))
}

fn snapshot_json(windows: &[store::Window], preferences: &store::Preferences) -> Result<Vec<u8>, Error> {
    let mut out = br#"{"windows":["#.to_vec();
    for (at, window) in windows.iter().enumerate() {
        if at > 0 {
            out.push(b',');
        }
        let updated =
            Timestamp::from_millisecond(window.updated_at_ms).map_err(|_| Error::new(Code::Internal, "marshal the app-state snapshot"))?;
        out.extend_from_slice(br#"{"window_id":"#);
        out.extend(marshal(&window.window_id)?);
        out.extend_from_slice(format!(r#","revision":{},"layout":"#, window.revision).as_bytes());
        out.extend(document(&window.layout)?);
        out.extend_from_slice(format!(r#","updated_at":"{updated}"}}"#).as_bytes());
    }
    out.push(b']');
    if preferences.revision != 0 {
        out.extend_from_slice(format!(r#","preferences":{{"revision":{},"preferences":"#, preferences.revision).as_bytes());
        out.extend(document(&preferences.document)?);
        out.push(b'}');
    }
    out.push(b'}');
    Ok(out)
}

pub(super) struct Topic {
    store: Arc<Store>,
}

impl Topic {
    pub(super) fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

impl DurableTopic for Topic {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        // One job on the storage thread: no write comes between the reads.
        Box::pin(self.store.call(|db| {
            let seq = store::last_seq(db)?;
            Ok((snapshot_json(&store::windows(db)?, &store::preferences(db)?)?, seq))
        }))
    }

    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        Box::pin(async move {
            // Nothing comes after a sequence no journal reaches.
            let Ok(seq) = i64::try_from(seq) else {
                return Ok(Some(Vec::new()));
            };
            let changes = self.store.call(move |db| store::changes_since(db, seq)).await?;
            Ok(changes.map(|changes| {
                changes
                    .into_iter()
                    .map(|change| Event::new(change.kind, payload(change.kind, &change.window_id, change.revision)).at(change.seq))
                    .collect()
            }))
        })
    }
}
