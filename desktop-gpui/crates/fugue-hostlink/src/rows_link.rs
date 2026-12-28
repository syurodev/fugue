//! The transcript side of the link thread (FUG-409): the reads the store sends, and the two topics of a selected
//! session. Same shape as `session_tree_link.rs`.
//!
//! `transcript:<id>` says a durable item or a turn state changed (the store reads the tail); `transcript-delta:<id>`
//! carries the text of the items being written. Neither payload is a row: a row only comes from a rows read.

use prost::Message;

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::error::LinkError;
use super::model::{Delta, Live};
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::pb::transcript::{TranscriptDelta, TranscriptDeltaSnapshot};
use super::rows::{clipped_view, ItemText, RowsCommand, RowsUpdate, RowsWindow, MAX_DELTA_ITEMS, MAX_ID_BYTES};
use super::worker::Updates;
use super::Update;

const EVENT_TRANSCRIPT_DELTA: &str = "transcript.delta";

/// A `transcript-delta:<id>` message as the deltas it carries; `None` for what the client does not read or cannot decode.
pub fn delta_change(message: SubscribeResponse) -> Option<Live> {
    match message.kind? {
        Kind::Snapshot(snapshot) => {
            let decoded = TranscriptDeltaSnapshot::decode(snapshot.state.as_slice()).ok()?;
            let skip = decoded.items.len().saturating_sub(MAX_DELTA_ITEMS);
            let items = decoded.items.into_iter().skip(skip).filter_map(delta).collect();
            Some(Live::Deltas { items, content_locked: decoded.content_locked })
        }
        Kind::Event(event) if event.r#type == EVENT_TRANSCRIPT_DELTA => {
            let decoded = TranscriptDelta::decode(event.payload.as_slice()).ok()?;
            delta(decoded).map(|d| Live::Deltas { items: vec![d], content_locked: false })
        }
        Kind::Event(_) | Kind::End(_) => None,
    }
}

fn delta(d: TranscriptDelta) -> Option<Delta> {
    (!d.item_id.is_empty() && d.item_id.len() <= MAX_ID_BYTES).then(|| {
        let kind = d.kind();
        let view = clipped_view(d.view);
        Delta { kind, item_id: d.item_id, base_revision: d.base_revision, text: view.text, truncated: view.truncated }
    })
}

/// Runs a read on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: RowsCommand) {
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let update = match command {
            RowsCommand::Read { session_id, tag, request } => {
                let result = client.transcript_rows(&session_id, request).await.map(Box::new).map_err(RpcFailure::from);
                RowsUpdate::Window { session_id, tag, result }
            }
            RowsCommand::Item { session_id, item_id } => {
                let result = client.transcript_item(&session_id, &item_id).await.map_err(RpcFailure::from);
                RowsUpdate::Item { session_id, item_id, result }
            }
            RowsCommand::Detail { session_id, item_id, full } => {
                let result = client.transcript_item_detail(&session_id, &item_id, full).await.map(Box::new).map_err(RpcFailure::from);
                RowsUpdate::Detail { session_id, item_id, full, result }
            }
            RowsCommand::LocalImage { session_id, workspace_id, root_name, path } => {
                let result = client.read_local_image(&workspace_id, &root_name, &path).await.map_err(RpcFailure::from);
                RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, result }
            }
            RowsCommand::RemoteImage { session_id, src } => {
                let result = client.read_remote_image(&session_id, &src).await.map_err(RpcFailure::from);
                RowsUpdate::RemoteImage { session_id, src, result }
            }
            RowsCommand::Attachment { session_id, item_id, index, opening } => {
                let result = client.read_message_attachment(&session_id, &item_id, index).await.map_err(RpcFailure::from);
                RowsUpdate::Attachment { session_id, item_id, index, opening, result }
            }
        };
        updates.send(Update::Rows(update));
    });
}

/// While there is no connection a read cannot run; the store is told so it does not wait for an answer.
pub fn refuse(updates: &Updates, command: RowsCommand) {
    let failure = || RpcFailure { code: "unavailable".into() };
    let update = match command {
        RowsCommand::Read { session_id, tag, .. } => RowsUpdate::Window { session_id, tag, result: Err(failure()) },
        RowsCommand::Item { session_id, item_id } => RowsUpdate::Item { session_id, item_id, result: Err(failure()) },
        RowsCommand::Detail { session_id, item_id, full } => RowsUpdate::Detail { session_id, item_id, full, result: Err(failure()) },
        RowsCommand::LocalImage { session_id, workspace_id, root_name, path } => {
            RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, result: Err(failure()) }
        }
        RowsCommand::RemoteImage { session_id, src } => RowsUpdate::RemoteImage { session_id, src, result: Err(failure()) },
        RowsCommand::Attachment { session_id, item_id, index, opening } => {
            RowsUpdate::Attachment { session_id, item_id, index, opening, result: Err(failure()) }
        }
    };
    updates.send(Update::Rows(update));
}

impl HostClient {
    /// One window of rows. The answer is read under the caps of `rows.rs`.
    pub async fn transcript_rows(&self, session_id: &str, request: super::rows::RowsRequest) -> Result<RowsWindow, LinkError> {
        let response = self.unary(&super::methods::TRANSCRIPT_ROWS_RPC, &request.into_pb(session_id)?).await?;
        RowsWindow::try_from(response)
    }

    /// The text of one item at its newest revision.
    pub async fn transcript_item(&self, session_id: &str, item_id: &str) -> Result<ItemText, LinkError> {
        if session_id.len() > super::rows::MAX_ID_BYTES || item_id.len() > super::rows::MAX_ID_BYTES {
            return Err(LinkError::Protocol("an id is too long"));
        }
        let request = super::pb::transcript::TranscriptItemRequest { session_id: session_id.to_owned(), item_id: item_id.to_owned() };
        Ok(ItemText::from(self.unary(&super::methods::TRANSCRIPT_ITEM_RPC, &request).await?))
    }

    /// The typed detail of one opened row (FUG-553).
    pub async fn transcript_item_detail(
        &self,
        session_id: &str,
        item_id: &str,
        full: bool,
    ) -> Result<super::detail::ItemDetail, LinkError> {
        if session_id.len() > super::rows::MAX_ID_BYTES || item_id.len() > super::rows::MAX_ID_BYTES {
            return Err(LinkError::Protocol("an id is too long"));
        }
        let request =
            super::pb::transcript::TranscriptItemDetailRequest { session_id: session_id.to_owned(), item_id: item_id.to_owned(), full };
        Ok(super::detail::ItemDetail::from(self.unary(&super::methods::TRANSCRIPT_ITEM_DETAIL_RPC, &request).await?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::host::{HostEvent, SnapshotEvent};
    use crate::pb::transcript::{TranscriptKind, TranscriptView};
    use crate::rows::MAX_TEXT_BYTES;

    fn delta_event(id: &str, text: &str) -> Vec<u8> {
        TranscriptDelta {
            item_id: id.into(),
            base_revision: 3,
            kind: TranscriptKind::AssistantMessage as i32,
            view: Some(TranscriptView { text: text.into(), ..Default::default() }),
        }
        .encode_to_vec()
    }

    fn deltas(live: Option<Live>) -> Vec<Delta> {
        match live {
            Some(Live::Deltas { items, .. }) => items,
            _ => panic!("not deltas"),
        }
    }

    #[test]
    fn a_delta_event_decodes_to_its_item_revision_kind_and_text() {
        let event = SubscribeResponse {
            kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: EVENT_TRANSCRIPT_DELTA.into(), payload: delta_event("a", "hi") })),
        };
        let d = deltas(delta_change(event));
        assert_eq!(
            (d[0].item_id.as_str(), d[0].base_revision, d[0].kind, d[0].text.as_str()),
            ("a", 3, TranscriptKind::AssistantMessage, "hi")
        );
    }

    #[test]
    fn a_delta_snapshot_decodes_every_item_and_drops_one_without_an_id() {
        let state = TranscriptDeltaSnapshot {
            content_locked: false,
            items: vec![
                TranscriptDelta { item_id: "a".into(), ..Default::default() },
                TranscriptDelta { item_id: String::new(), ..Default::default() },
                TranscriptDelta { item_id: "x".repeat(super::super::rows::MAX_ID_BYTES + 1), ..Default::default() },
            ],
        }
        .encode_to_vec();
        let snapshot = SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { state, ..Default::default() })) };
        assert_eq!(deltas(delta_change(snapshot)).len(), 1);
    }

    #[test]
    fn a_delta_snapshot_keeps_the_newest_items_under_the_cap_clips_text_and_carries_the_lock() {
        let big = TranscriptView { text: "x".repeat(MAX_TEXT_BYTES + 5), ..Default::default() };
        let mut items: Vec<TranscriptDelta> =
            (0..MAX_DELTA_ITEMS + 3).map(|i| TranscriptDelta { item_id: format!("i{i}"), ..Default::default() }).collect();
        items[MAX_DELTA_ITEMS + 2].view = Some(big);
        let state = TranscriptDeltaSnapshot { content_locked: true, items }.encode_to_vec();
        let snapshot = SubscribeResponse { kind: Some(Kind::Snapshot(SnapshotEvent { state, ..Default::default() })) };
        let Some(Live::Deltas { items, content_locked }) = delta_change(snapshot) else { panic!("not deltas") };
        assert!(content_locked);
        assert_eq!((items.len(), items[0].item_id.as_str()), (MAX_DELTA_ITEMS, "i3"));
        let last = &items[MAX_DELTA_ITEMS - 1];
        assert!(last.text.len() <= MAX_TEXT_BYTES && last.truncated);
    }

    #[test]
    fn another_event_type_and_a_payload_that_does_not_decode_are_ignored() {
        let other = HostEvent { sequence: 1, r#type: "transcript.item".into(), payload: delta_event("a", "x") };
        assert!(delta_change(SubscribeResponse { kind: Some(Kind::Event(other)) }).is_none());
        let bad = HostEvent { sequence: 1, r#type: EVENT_TRANSCRIPT_DELTA.into(), payload: vec![0xff, 0xff] };
        assert!(delta_change(SubscribeResponse { kind: Some(Kind::Event(bad)) }).is_none());
        assert!(delta_change(SubscribeResponse { kind: None }).is_none());
    }
}
