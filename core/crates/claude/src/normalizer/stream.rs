//! stream_event: text and thinking deltas become live partials, each under the id and kind its
//! item will be recorded with. Tool input deltas are dropped.

use std::collections::HashMap;
use std::sync::Arc;

use fugue_platform::ids::is_uuid;
use fugue_transcript::Kind;
use fugue_vendor_contract::{Observation, Partial};

use super::{Frame, Normalizer};
use crate::limits::{prefix, safe_id, MAX_ALL_STREAM_BYTES, MAX_ID_BYTES, MAX_STREAMS, MAX_STREAM_BYTES};
use crate::redact::cut;
use crate::wire::{Obj, Read};

/// A text or a thought that streams and has no item of its own yet.
pub(super) struct Block {
    pub(super) id: String,
    pub(super) kind: Kind,
    pub(super) text: Arc<String>,
    /// The turn it started in.
    pub(super) turn: String,
    /// The subagent item that owns it; empty for the lead's.
    pub(super) task: String,
    pub(super) model: String,
    /// Where it stands among the open blocks: the order they started in.
    order: u64,
    /// The closing session's CLI gave the whole block, so it was not cut off.
    pub(super) whole: bool,
}

#[derive(Default)]
pub(super) struct Streams {
    blocks: HashMap<(String, i64), Block>,
    /// The blocks of each kind started in a message, and whether it is a subagent's.
    ordinals: HashMap<(String, Kind2), (u64, bool)>,
    /// The model of a message, from its `message_start`.
    models: HashMap<String, String>,
    bytes: usize,
    opened: u64,
    /// The vault is locked: no text of a block is held.
    locked: bool,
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
    /// Forgets the lead's blocks at the end of its turn; a subagent's goes on.
    pub(super) fn end_turn(&mut self) {
        let lead: Vec<_> = self.blocks.iter().filter(|(_, b)| b.task.is_empty()).map(|(key, _)| key.clone()).collect();
        lead.iter().for_each(|key| self.remove(key));
        self.ordinals.retain(|_, (_, nested)| *nested);
        self.models.retain(|message, _| self.ordinals.keys().any(|(m, _)| m == message));
        self.started = None;
    }

    /// The item of a block was recorded from the CLI's own frame: it is not kept a second time.
    pub(super) fn delivered(&mut self, id: &str) {
        let key = self.blocks.iter().find(|(_, b)| b.id == id).map(|(key, _)| key.clone());
        key.iter().for_each(|key| self.remove(key));
    }

    /// Takes the CLI's own frame for the oldest open block of a message and kind that it has not given whole yet. Its
    /// text goes in place of what streamed, within the same bounds; an empty one leaves that. `aborted`, or a cut,
    /// leaves the block not whole.
    pub(super) fn complete(&mut self, message: &str, kind: Kind, text: &str, aborted: bool) {
        let open = |((m, _), block): &(&(String, i64), &mut Block)| m == message && block.kind == kind && !block.whole;
        let Some((_, block)) = self.blocks.iter_mut().filter(open).min_by_key(|(_, block)| block.order) else { return };
        block.whole = !aborted;
        if text.is_empty() {
            return;
        }
        let others = self.bytes.saturating_sub(block.text.len());
        let kept = prefix(text, MAX_STREAM_BYTES.min(MAX_ALL_STREAM_BYTES.saturating_sub(others)));
        block.whole &= kept.len() == text.len();
        block.text = Arc::new(kept.to_owned());
        self.bytes = others + kept.len();
    }

    /// Every open block, oldest first; none is left.
    pub(super) fn take_open(&mut self) -> Vec<(String, Block)> {
        let mut open: Vec<_> = std::mem::take(&mut self.blocks).into_iter().map(|((message, _), block)| (message, block)).collect();
        open.sort_by_key(|(_, block)| block.order);
        self.bytes = 0;
        open
    }

    fn hold(&mut self, hold: bool) {
        self.locked = !hold;
        if self.locked {
            self.blocks.clear();
            self.bytes = 0;
        }
    }

    fn remove(&mut self, key: &(String, i64)) {
        if let Some(block) = self.blocks.remove(key) {
            self.bytes = self.bytes.saturating_sub(block.text.len());
        }
    }

    fn drop_message(&mut self, message: &str) {
        self.ordinals.retain(|(m, _), _| m != message);
        self.models.remove(message);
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
    /// The model a `message_start` names.
    model: String,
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
    let model = event.obj("message").and_then(|m| m.str("model")).unwrap_or_default();
    Ok(Event { kind: event.str("type")?, index: event.int("index")?, block, delta, message, model })
}

impl Normalizer {
    /// The item whose live text the last frame started anew, once: what was sent of an earlier
    /// stream under this id does not count for it.
    pub fn take_started_stream(&mut self) -> Option<String> {
        self.streams.started.take()
    }

    /// The vault locked (`false`): the text held of unfinished answers goes, and none is held until it opens.
    pub fn hold_text(&mut self, hold: bool) {
        self.streams.hold(hold);
        self.hold_notices(hold);
    }

    pub(super) fn stream(&mut self, frame: &Frame<'_>) -> Observation {
        let mut turn = self.current_turn();
        // Output with no turn open, after a background task, belongs to a vendor turn of its own, as a recorded frame of
        // it does. Only a block that ends up cut off is stored under this one.
        // A turn the CLI begins by itself is known from its first message on, not only from the first whole block:
        // a Stop must be offered while that one is written.
        let begins = frame.body.obj("event").and_then(|event| event.str("type")).is_ok_and(|kind| kind == "message_start");
        if turn.is_empty() && (self.live || begins) && is_uuid(&frame.env.uuid) {
            turn = format!("vendor-{}", frame.env.uuid);
            if begins {
                self.vendor_turn.clone_from(&turn);
            }
        }
        self.streamed(frame, &turn, "")
    }

    /// A stream event of the lead, or of the subagent item `task`, whose block goes under `turn`.
    pub(super) fn streamed(&mut self, frame: &Frame<'_>, turn: &str, task: &str) -> Observation {
        let event = match read(&frame.body) {
            Ok(event) if !event.kind.is_empty() => event,
            _ => return self.unsupported(&frame.env, "stream_event"),
        };
        if event.message.is_empty() || !safe_id(&event.message) {
            return Observation::default();
        }
        let key = (event.message, event.index);
        match event.kind.as_str() {
            "message_start" => {
                // The CLI is calling the model now: what follows is no startup output.
                self.live |= task.is_empty();
                self.message_model(&key.0, &event.model);
            }
            "content_block_start" => self.start_block(key, event.block.as_ref(), turn, task),
            "content_block_stop" => self.streams.remove(&key),
            "message_stop" => self.streams.drop_message(&key.0),
            "content_block_delta" => return self.delta(&key, event.delta.as_ref()),
            _ => {}
        }
        Observation::default()
    }

    /// What a closing session still takes of the stream: the text of a block that is open. Nothing starts and nothing
    /// ends.
    pub(super) fn extend_block(&mut self, frame: &Frame<'_>) {
        let Ok(event) = read(&frame.body) else { return };
        if event.kind == "content_block_delta" {
            self.delta(&(event.message, event.index), event.delta.as_ref());
        }
    }

    fn message_model(&mut self, message: &str, model: &str) {
        if !model.is_empty() && self.streams.models.len() < MAX_STREAMS {
            let model = cut(self.redactor.as_ref(), model, MAX_ID_BYTES);
            self.streams.models.insert(message.to_owned(), model);
        }
    }

    /// The ordinal counts per block type, as the recorded ids do.
    fn start_block(&mut self, key: (String, i64), block: Option<&Obj<'_>>, turn: &str, task: &str) {
        let kind = match block.and_then(|b| b.str("type").ok()).as_deref() {
            Some("text") => Kind2::Text,
            Some("thinking") => Kind2::Thinking,
            _ => return,
        };
        let streams = &mut self.streams;
        if streams.blocks.len() >= MAX_STREAMS || streams.ordinals.len() >= MAX_STREAMS {
            return;
        }
        let (ordinal, _) = streams.ordinals.entry((key.0.clone(), kind)).or_insert((0, !task.is_empty()));
        *ordinal += 1;
        // Counted also while locked, or a later block of the message would get this one's id.
        if streams.locked {
            return;
        }
        streams.opened += 1;
        let block = Block {
            id: text_item_id(&key.0, kind, *ordinal),
            kind: kind.item(),
            text: Arc::default(),
            turn: turn.to_owned(),
            task: task.to_owned(),
            model: streams.models.get(&key.0).cloned().unwrap_or_default(),
            order: streams.opened,
            whole: false,
        };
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
