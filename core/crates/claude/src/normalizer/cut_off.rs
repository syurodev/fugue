//! An answer that ends before it is finished: its session closes, the CLI exits or its output cannot be read, or the
//! host stops. The text that streamed is recorded as a message of its own, marked as cut off, unless the CLI still gave
//! the block itself (`docs/ports.md`).

use std::sync::Arc;

use fugue_transcript::{
    AssistantMessageContent, AssistantMessageMetadata, Content, Item, Kind, Metadata, ReasoningContent, ReasoningMetadata,
};

use super::tools::read_message;
use super::{Envelope, Frame, Normalizer};
use crate::limits::{prefix, MAX_STREAM_BYTES};
use crate::wire::Obj;

impl Normalizer {
    /// One line of a closing session: only what completes a block that is open. No item, turn, tool call, request or
    /// steer comes of it; what it completes is recorded when the stream ends.
    pub fn normalize_closing(&mut self, line: &[u8]) {
        let Ok(text) = self.text_of(line) else { return };
        let Ok(frame) = Obj::parse(&text).and_then(|body| Ok(Frame { env: Envelope::read(&body)?, body })) else { return };
        match frame.env.kind.as_str() {
            "stream_event" => self.extend_block(&frame),
            "assistant" => self.complete_blocks(&frame.body),
            _ => {}
        }
    }

    /// The CLI's own frame of an open block has its text as far as it got; `aborted` says it is not the whole of it.
    fn complete_blocks(&mut self, body: &Obj<'_>) {
        let Ok(message) = read_message(self.redactor.as_ref(), body) else { return };
        let aborted = body.bool("aborted").unwrap_or(false);
        for block in &message.blocks {
            let (kind, text) = match block.kind.as_str() {
                "text" => (Kind::AssistantMessage, &block.text),
                "thinking" => (Kind::Reasoning, &block.thinking),
                _ => continue,
            };
            let Some(open) = self.streams.open_mut(&message.id, kind) else { continue };
            open.whole = !aborted;
            // A thought whose text the vendor keeps to itself leaves what streamed.
            if !text.is_empty() {
                open.text = Arc::new(prefix(text, MAX_STREAM_BYTES).to_owned());
            }
        }
    }

    /// The items of the blocks still open, in the order they started; a block with no text is none.
    pub(super) fn cut_off_records(&mut self) -> Vec<Item> {
        let open = self.streams.take_open();
        let mut records = Vec::new();
        for (message, block) in open {
            if block.text.is_empty() {
                continue;
            }
            let (task_id, cut_off, text) = (block.task, !block.whole, Arc::unwrap_or_clone(block.text));
            let (metadata, content) = if block.kind == Kind::Reasoning {
                let metadata = ReasoningMetadata { status: "plain".to_owned(), task_id, cut_off };
                (Metadata::Reasoning(metadata), Content::Reasoning(ReasoningContent { text }))
            } else {
                let metadata = AssistantMessageMetadata { model_id: block.model, task_id, cut_off };
                (Metadata::AssistantMessage(metadata), Content::AssistantMessage(AssistantMessageContent { text }))
            };
            // Output that started with no turn open, after a background task, gets a vendor turn of its own.
            let turn = if block.turn.is_empty() { format!("vendor-{message}") } else { block.turn };
            records.push(self.item(block.id, turn, message, metadata, content));
        }
        records
    }
}
