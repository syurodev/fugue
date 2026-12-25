//! stream_event: text and thinking deltas become live partials, each under the id and kind its
//! item will be recorded with. Tool input deltas are dropped.

use std::collections::HashMap;
use std::sync::Arc;

use fugue_transcript::Kind;
use fugue_vendor_contract::{Observation, Partial};

use super::{Frame, Normalizer};
use crate::limits::{prefix, safe_id, MAX_ALL_STREAM_BYTES, MAX_STREAMS, MAX_STREAM_BYTES};
use crate::wire::{Obj, Read};

struct Block {
    id: String,
    kind: Kind,
    text: Arc<String>,
}

#[derive(Default)]
pub(super) struct Streams {
    blocks: HashMap<(String, i64), Block>,
    ordinals: HashMap<(String, Kind2), u64>,
    bytes: usize,
    /// The item id of the block the last frame started.
    started: Option<String>,
}

/// The two block types that stream.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind2 {
    Text,
    Thinking,
}

impl Kind2 {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Thinking => "thinking",
        }
    }

    const fn item(self) -> Kind {
        match self {
            Self::Text => Kind::AssistantMessage,
            Self::Thinking => Kind::Reasoning,
        }
    }
}

/// The id of a message's nth text or thinking item.
pub(super) fn text_item_id(message: &str, block: Kind2, ordinal: u64) -> String {
    format!("{message}-{}-{ordinal}", block.name())
}

impl Streams {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn remove(&mut self, key: &(String, i64)) {
        if let Some(block) = self.blocks.remove(key) {
            self.bytes = self.bytes.saturating_sub(block.text.len());
        }
    }

    fn drop_message(&mut self, message: &str) {
        self.ordinals.retain(|(m, _), _| m != message);
        let keys: Vec<_> = self.blocks.keys().filter(|(m, _)| m == message).cloned().collect();
        for key in &keys {
            self.remove(key);
        }
    }
}

struct Event<'a> {
    kind: String,
    index: i64,
    block: Option<Obj<'a>>,
    delta: Option<Obj<'a>>,
    message: String,
}

fn read<'a>(body: &Obj<'a>) -> Read<Event<'a>> {
    let message = body.str("api_message_id")?;
    let event = body.obj("event")?;
    let block = event.get("content_block").map(|raw| Obj::parse(raw.get())).transpose()?;
    let delta = event.get("delta").map(|raw| Obj::parse(raw.get())).transpose()?;
    // Both halves are read as Go decodes them: a field of the wrong type refuses the event.
    if let Some(block) = &block {
        for field in ["type", "text", "thinking", "signature", "id", "name"] {
            block.str(field)?;
        }
    }
    if let Some(delta) = &delta {
        for field in ["type", "text", "thinking", "partial_json", "stop_reason"] {
            delta.str(field)?;
        }
    }
    Ok(Event { kind: event.str("type")?, index: event.int("index")?, block, delta, message })
}

impl Normalizer {
    /// The item whose live text the last frame started anew, once: what was sent of an earlier
    /// stream under this id does not count for it.
    pub fn take_started_stream(&mut self) -> Option<String> {
        self.streams.started.take()
    }

    pub(super) fn stream(&mut self, frame: &Frame<'_>) -> Observation {
        let event = match read(&frame.body) {
            Ok(event) if !event.kind.is_empty() => event,
            _ => return self.unsupported(&frame.env, "stream_event"),
        };
        if event.message.is_empty() || !safe_id(&event.message) {
            return Observation::default();
        }
        let key = (event.message, event.index);
        match event.kind.as_str() {
            "content_block_start" => self.start_block(key, event.block.as_ref()),
            "content_block_stop" => self.streams.remove(&key),
            "message_stop" => self.streams.drop_message(&key.0),
            "content_block_delta" => return self.delta(&key, event.delta.as_ref()),
            _ => {}
        }
        Observation::default()
    }

    /// The ordinal counts per block type, as the recorded ids do.
    fn start_block(&mut self, key: (String, i64), block: Option<&Obj<'_>>) {
        let kind = match block.and_then(|b| b.str("type").ok()).as_deref() {
            Some("text") => Kind2::Text,
            Some("thinking") => Kind2::Thinking,
            _ => return,
        };
        let streams = &mut self.streams;
        if streams.blocks.len() >= MAX_STREAMS || streams.ordinals.len() >= MAX_STREAMS {
            return;
        }
        let ordinal = streams.ordinals.entry((key.0.clone(), kind)).or_insert(0);
        *ordinal += 1;
        let block = Block { id: text_item_id(&key.0, kind, *ordinal), kind: kind.item(), text: Arc::default() };
        streams.started = Some(block.id.clone());
        streams.remove(&key);
        streams.blocks.insert(key, block);
    }

    fn delta(&mut self, key: &(String, i64), delta: Option<&Obj<'_>>) -> Observation {
        let streams = &mut self.streams;
        let (Some(delta), Some(block)) = (delta, streams.blocks.get_mut(key)) else { return Observation::default() };
        let field = match (delta.str("type").ok().as_deref(), block.kind) {
            (Some("text_delta"), Kind::AssistantMessage) => "text",
            (Some("thinking_delta"), Kind::Reasoning) => "thinking",
            _ => return Observation::default(),
        };
        let Ok(text) = delta.str(field) else { return Observation::default() };
        let room = MAX_STREAM_BYTES.saturating_sub(block.text.len()).min(MAX_ALL_STREAM_BYTES.saturating_sub(streams.bytes));
        if room == 0 && !text.is_empty() {
            return Observation::default();
        }
        let text = prefix(&text, room);
        Arc::make_mut(&mut block.text).push_str(text);
        streams.bytes += text.len();
        let partial = Partial { item_id: block.id.clone(), kind: block.kind, text: Arc::clone(&block.text) };
        Observation { partial: Some(partial), ..Observation::default() }
    }
}
