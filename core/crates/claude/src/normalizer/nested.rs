//! Frames carrying parent_tool_use_id: child items linked to their owning subagent item by
//! `task_id`, without touching the lead turn's state.

use fugue_transcript::{Content, Kind, Metadata, ToolCallContent, ToolCallMetadata};
use fugue_vendor_contract::{Observation, SubagentObservation};

use super::stream::Kind2;
use super::tools::{is_subagent_tool, read_message, tool_name, Block, PENDING};
use super::user::tool_results;
use super::{Frame, Normalizer};
use crate::limits::safe_id;

/// The deepest chain of nested subagents followed to the owning item.
const MAX_NEST_DEPTH: usize = 16;

impl Normalizer {
    pub(super) fn nested(&mut self, frame: &Frame<'_>) -> Observation {
        self.nested += 1;
        let mut observation = Observation { nested: self.nested, ..Observation::default() };
        let Some(parent) = self.owning_subagent(&frame.env.parent_tool_use_id) else { return observation };
        let events = self.subagents.count_event(&parent);
        observation.subagent = Some(SubagentObservation { parent_item_id: parent.clone(), events });
        match frame.env.kind.as_str() {
            "assistant" => self.nested_assistant(frame, &parent, &mut observation),
            "user" => self.nested_user(frame, &parent, &mut observation),
            // Held for a session that ends mid-block; a subagent's text is not shown while it streams.
            "stream_event" => {
                let turn = self.items.get(&parent).map(|item| item.turn_id.clone()).unwrap_or_default();
                self.streamed(frame, &turn, &parent);
            }
            _ => {}
        }
        observation
    }

    /// The top-level subagent item that owns `id`.
    pub(super) fn owning_subagent(&self, id: &str) -> Option<String> {
        let mut current = id.to_owned();
        for _ in 0..MAX_NEST_DEPTH {
            if current.is_empty() {
                return None;
            }
            current = self.subagents.original(&current).to_owned();
            if self.is_kind(&current, Kind::Subagent) {
                return Some(current);
            }
            let next = self.subagents.parent(&current)?;
            if next == current {
                return None;
            }
            current = next.to_owned();
        }
        None
    }

    fn nested_assistant(&mut self, frame: &Frame<'_>, parent: &str, observation: &mut Observation) {
        let Ok(message) = read_message(self.redactor.as_ref(), &frame.body) else { return };
        if !safe_id(&message.id) {
            return;
        }
        observation.updates.extend(self.subagent_model(&frame.env.parent_tool_use_id, parent, &message.model));
        if message.cut {
            let mapped = self.unsupported(&frame.env, "assistant/too_many_blocks");
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        let raw_ref = self.raw_ref(&frame.env);
        let Some(turn) = self.items.get(parent).map(|item| item.turn_id.clone()) else { return };
        for block in &message.blocks {
            let item = match block.kind.as_str() {
                "text" => Some(self.text_item(&message, block, Kind2::Text, parent)),
                "thinking" => Some(self.text_item(&message, block, Kind2::Thinking, parent)),
                "tool_use" => self.nested_tool(block, parent, &raw_ref),
                _ => None,
            };
            if let Some(mut item) = item {
                item.turn_id.clone_from(&turn);
                // Only a tracked call is owned: an untracked one could never be released.
                if item.kind == Kind::ToolCall && self.items.put(item.clone()) {
                    self.subagents.adopt(parent, &item.id);
                    if matches!(&item.metadata, Some(Metadata::ToolCall(meta)) if is_subagent_tool(&meta.tool_name)) {
                        self.subagents.set_parent(&item.id, parent);
                    }
                }
                observation.records.push(item);
            }
        }
    }

    /// The model a subagent's own frames name; a frame of a deeper one names another agent's.
    fn subagent_model(&mut self, from: &str, parent: &str, model: &str) -> Option<fugue_vendor_contract::Update> {
        let model = Some(model.trim()).filter(|m| !m.is_empty() && !m.starts_with('<'))?;
        match self.metadata(parent) {
            Some(Metadata::Subagent(meta)) if meta.model_id != model && self.subagents.original(from) == parent => {}
            _ => return None,
        }
        let model = model.to_owned();
        self.update(parent, |item| {
            if let Some(Metadata::Subagent(meta)) = &mut item.metadata {
                meta.model_id = model;
            }
        })
    }

    fn nested_tool(&mut self, block: &Block, parent: &str, raw_ref: &str) -> Option<fugue_transcript::Item> {
        if block.id.is_empty() || !safe_id(&block.id) {
            return None;
        }
        let metadata = ToolCallMetadata {
            tool_name: tool_name(self.redactor.as_ref(), &block.name),
            status: PENDING.to_owned(),
            task_id: parent.to_owned(),
            ..ToolCallMetadata::default()
        };
        let content = ToolCallContent { title: block.name.clone(), input: block.input.clone(), output: String::new() };
        Some(self.item(block.id.clone(), String::new(), raw_ref.to_owned(), Metadata::ToolCall(metadata), Content::ToolCall(content)))
    }

    fn nested_user(&mut self, frame: &Frame<'_>, parent: &str, observation: &mut Observation) {
        let Ok(message) = frame.body.obj("message") else { return };
        let (results, dropped) = tool_results(message.get("content"));
        if dropped {
            let mapped = self.unsupported(&frame.env, "user/too_many_blocks");
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        for result in results {
            let id = &result.tool_use_id;
            if !self.is_kind(id, Kind::ToolCall) {
                continue;
            }
            let cut = self.cut_for_send(&frame.body, id);
            let output = cut.map_or_else(|| super::user::result_text(result.content), str::to_owned);
            observation.updates.extend(self.tool_update(id, result.is_error, output, cut.is_some()));
            if let Some(mut change) = self.file_change_of(id, result.is_error) {
                if let Some(Metadata::FileChange(meta)) = &mut change.metadata {
                    parent.clone_into(&mut meta.task_id);
                }
                observation.records.push(change);
            }
            self.release_tool_call(id);
        }
    }
}
