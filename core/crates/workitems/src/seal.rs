//! The sealed columns: the record binding of each, and the vault as one operation found it.

use std::collections::BTreeMap;

use fugue_platform::errcode::{Code, Error};
use fugue_vault::{RecordBinding, State, Vault};
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::error::{internal, locked, Failure};
use crate::gojson;
use crate::records::Snapshot;
use crate::store::Parts;

const KEY_ID: &str = "v1";

fn binding<'a>(record_type: &'static str, record_id: &'a str) -> RecordBinding<'a> {
    RecordBinding { record_type, record_id, key_id: KEY_ID }
}

/// The title of the local item `item_id`.
pub(crate) fn item(item_id: &str) -> RecordBinding<'_> {
    binding("workitems.item", item_id)
}

/// The snapshot payload of the item `item_id`.
pub(crate) fn snapshot(item_id: &str) -> RecordBinding<'_> {
    binding("workitems.snapshot", item_id)
}

/// The text of the step `step_id`.
pub(crate) fn step(step_id: &str) -> RecordBinding<'_> {
    binding("workitems.step", step_id)
}

/// The note of the item `item_id`.
pub(crate) fn note(item_id: &str) -> RecordBinding<'_> {
    binding("workitems.note", item_id)
}

/// The sealed part of a snapshot row.
#[derive(Default, Deserialize)]
pub(crate) struct Payload {
    #[serde(default)]
    pub(crate) title: Option<String>,
    #[serde(default)]
    pub(crate) assignee: Option<String>,
    #[serde(default)]
    pub(crate) fields: Option<BTreeMap<String, String>>,
}

/// The vault as one operation found it when it started on the database thread.
pub(crate) struct Access<'a> {
    vault: &'a Vault,
    #[cfg(test)]
    parts: &'a Parts,
    epoch: fugue_vault::Snapshot,
}

impl<'a> Access<'a> {
    pub(crate) fn new(parts: &'a Parts) -> Self {
        Self::under(parts, parts.vault.snapshot())
    }

    /// The vault as a caller found it before it asked: what it commits is refused once the vault
    /// was locked since.
    pub(crate) fn under(parts: &'a Parts, epoch: fugue_vault::Snapshot) -> Self {
        Self {
            vault: &parts.vault,
            #[cfg(test)]
            parts,
            epoch,
        }
    }

    pub(crate) fn unlocked(&self) -> bool {
        self.epoch.state == State::Unlocked
    }

    pub(crate) fn require_unlocked(&self) -> Result<(), Failure> {
        match self.unlocked() {
            true => Ok(()),
            false => Err(locked()),
        }
    }

    /// Runs `action`, a commit or the hand-over of an answer. An operation that started unlocked
    /// may have sealed or opened content: it runs only while the vault has not been locked since.
    pub(crate) fn held<T>(&self, action: impl FnOnce() -> Result<T, Error>) -> Result<T, Failure> {
        #[cfg(test)]
        if let Some(hook) = self.parts.before_held.lock().unwrap().take() {
            hook();
        }
        let done = match self.unlocked() {
            true => self.vault.with_unlocked(&self.epoch, action),
            false => action(),
        };
        done.map_err(Failure::from)
    }

    pub(crate) fn seal(&self, binding: RecordBinding<'_>, text: &str) -> Result<Vec<u8>, Failure> {
        self.vault.seal_record(binding, text.as_bytes()).map_err(|err| Error::wrap(err.code(), "seal workitem record", err).into())
    }

    /// The text of a sealed column; an empty column is an empty text, as the Go host reads it.
    pub(crate) fn open(&self, binding: RecordBinding<'_>, sealed: &[u8]) -> Result<String, Failure> {
        if sealed.is_empty() {
            return Ok(String::new());
        }
        let plain = self.vault.open_record(binding, sealed).map_err(|err| Error::wrap(err.code(), "open workitem record", err))?;
        std::str::from_utf8(plain.reveal()).map(str::to_owned).map_err(|_| internal("a workitem record is not text"))
    }

    /// The payload bytes are the ones the Go host seals for the same snapshot.
    pub(crate) fn seal_snapshot(&self, item_id: &str, value: &Snapshot) -> Result<Vec<u8>, Failure> {
        let json = Zeroizing::new(gojson::payload(value));
        self.vault.seal_record(snapshot(item_id), json.as_bytes()).map_err(|err| {
            let message = "seal snapshot record";
            Error::wrap(err.code(), message, err).into()
        })
    }

    pub(crate) fn open_snapshot(&self, item_id: &str, sealed: &[u8]) -> Result<Payload, Failure> {
        if sealed.is_empty() {
            return Ok(Payload::default());
        }
        let plain =
            self.vault.open_record(snapshot(item_id), sealed).map_err(|err| Error::wrap(err.code(), "open snapshot record", err))?;
        // The parse error is dropped: it may quote the payload.
        let parsed: Option<Payload> =
            serde_json::from_slice(plain.reveal()).map_err(|_| Error::new(Code::Internal, "unmarshal snapshot payload"))?;
        Ok(parsed.unwrap_or_default())
    }
}
