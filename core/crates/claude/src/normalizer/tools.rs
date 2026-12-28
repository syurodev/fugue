//! assistant frames: text and thinking blocks, and tool_use into tool_call, plan and subagent
//! items. Item identity is the vendor's own id.

use fugue_transcript::{
    AssistantMessageContent, AssistantMessageMetadata, Content, Item, Metadata, PlanContent, PlanMetadata, ReasoningContent,
    ReasoningMetadata, Redactor, SubagentContent, SubagentMetadata, ToolCallContent, ToolCallMetadata,
};
use fugue_vendor_contract::Observation;

use super::stream::{text_item_id, Kind2};
use super::{records, updates, Frame, Normalizer};
use crate::limits::{safe_id, MAX_BLOCKS, MAX_ID_BYTES, MAX_SUBAGENT_DESCRIPTION, MAX_SUBAGENT_PROMPT};
use crate::redact::cut;
use crate::wire::{self, Obj, Read};

pub(super) const PENDING: &str = "pending";
pub(super) const SUCCEEDED: &str = "succeeded";
pub(super) const FAILED: &str = "failed";
/// How it ended is not known.
pub(super) const UNKNOWN: &str = "unknown";

/// One content block.
pub(super) struct Block {
    pub(super) kind: String,
    pub(super) text: String,
    pub(super) thinking: String,
    pub(super) id: String,
    pub(super) name: String,
    /// The tool input, byte for byte.
    pub(super) input: String,
}

pub(super) struct Message {
    pub(super) id: String,
    pub(super) model: String,
    pub(super) blocks: Vec<Block>,
    /// The message had more blocks than are mapped.
    pub(super) cut: bool,
}

fn block(block: &Obj<'_>) -> Read<Block> {
    block.str("signature")?;
    Ok(Block {
        kind: block.str("type")?,
        text: block.str("text")?,
        thinking: block.str("thinking")?,
        id: block.str("id")?,
        name: block.str("name")?,
        input: block.get("input").map(|raw| raw.get().to_owned()).unwrap_or_default(),
    })
}

pub(super) fn read_message(redactor: &dyn Redactor, body: &Obj<'_>) -> Read<Message> {
    let message = body.obj("message")?;
    message.str("role")?;
    let model = cut(redactor, &message.str("model")?, MAX_ID_BYTES);
    let raw = message.list("content")?.unwrap_or_default();
    let cut = raw.len() > MAX_BLOCKS;
    let blocks = raw.into_iter().take(MAX_BLOCKS).map(|b| Obj::parse(b.get()).and_then(|b| block(&b))).collect::<Read<_>>()?;
    Ok(Message { id: message.str("id")?, model, blocks, cut })
}

/// The Agent tool, `Task` in older builds.
pub(super) fn is_subagent_tool(name: &str) -> bool {
    name == "Agent" || name == "Task"
}

pub(super) fn tool_name(redactor: &dyn Redactor, name: &str) -> String {
    cut(redactor, name, MAX_ID_BYTES)
}

impl Normalizer {
    pub(super) fn assistant(&mut self, frame: &Frame<'_>) -> Observation {
        let message = match read_message(self.redactor.as_ref(), &frame.body) {
            Ok(message) if safe_id(&message.id) => message,
            _ => return self.unsupported(&frame.env, &frame.env.label()),
        };
        // Output with no turn open, after a background task, gets a vendor turn of its own.
        if self.live && self.active_turn_id().is_empty() && fugue_platform::ids::is_uuid(&frame.env.uuid) {
            self.vendor_turn = format!("vendor-{}", frame.env.uuid);
        }
        if let Some(refused) = self.refused_command(frame, &message) {
            return refused;
        }
        let mut observation = Observation::default();
        for block in &message.blocks {
            let mapped = match block.kind.as_str() {
                "text" => records(vec![self.text_item(&message, block, Kind2::Text, "")]),
                "thinking" => records(vec![self.text_item(&message, block, Kind2::Thinking, "")]),
                "tool_use" => self.tool_use(frame, block),
                other => {
                    let label = format!("assistant/{other}");
                    self.unsupported(&frame.env, &label)
                }
            };
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        if message.cut {
            let mapped = self.unsupported(&frame.env, "assistant/too_many_blocks");
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        observation
    }

    /// The CLI refuses a command of its own as an answer of no model; it is a notice, not a reply of Claude.
    fn refused_command(&mut self, frame: &Frame<'_>, message: &Message) -> Option<Observation> {
        if message.model != "<synthetic>" {
            return None;
        }
        // The answer of a `/compact` that failed: the compaction's own row says it.
        if frame.body.get("local_command_source").is_some() && self.repeats_a_failed_compaction(&self.current_turn()) {
            return Some(Observation::default());
        }
        let failed = frame.body.obj("local_command_outcome").and_then(|outcome| outcome.str("kind")).is_ok_and(|kind| kind == "failed");
        if !failed {
            return None;
        }
        let said: Vec<&str> = message.blocks.iter().map(|block| block.text.as_str()).collect();
        let text = crate::vendor_text::sanitize(self.redactor.as_ref(), &said.join("\n"));
        (!text.is_empty()).then(|| self.system_notice(&frame.env, super::WARNING, "local_command_failed", text))
    }

    /// A message can arrive one block per event, so text and thinking ids count per message.
    pub(super) fn text_item(&mut self, message: &Message, block: &Block, kind: Kind2, task_id: &str) -> Item {
        let key = format!("{}:{}", message.id, block.kind);
        let ordinal = match self.counters.get_mut(&key) {
            Some(count) => {
                *count += 1;
                *count
            }
            None => {
                self.counters.insert(&key, 1);
                1
            }
        };
        let task_id = task_id.to_owned();
        let (metadata, content) = match kind {
            Kind2::Text => (
                Metadata::AssistantMessage(AssistantMessageMetadata { model_id: message.model.clone(), task_id, cut_off: false }),
                Content::AssistantMessage(AssistantMessageContent { text: block.text.clone() }),
            ),
            Kind2::Thinking => (
                Metadata::Reasoning(ReasoningMetadata { status: "plain".to_owned(), task_id, cut_off: false }),
                Content::Reasoning(ReasoningContent { text: block.thinking.clone() }),
            ),
        };
        let id = text_item_id(&message.id, kind, ordinal);
        self.streams.delivered(&id);
        self.item(id, self.current_turn(), message.id.clone(), metadata, content)
    }

    /// Without a usable tool_use id no update could ever match, so the event becomes a notice.
    fn tool_use(&mut self, frame: &Frame<'_>, block: &Block) -> Observation {
        if block.id.is_empty() || !safe_id(&block.id) {
            return self.unsupported(&frame.env, "assistant/tool_use");
        }
        if block.name == "TodoWrite" {
            return self.plan(frame, block);
        }
        let raw_ref = self.raw_ref(&frame.env);
        let item = if is_subagent_tool(&block.name) {
            self.subagent_item(block, raw_ref)
        } else {
            let metadata = ToolCallMetadata {
                tool_name: tool_name(self.redactor.as_ref(), &block.name),
                status: PENDING.to_owned(),
                ..ToolCallMetadata::default()
            };
            let content = ToolCallContent { title: block.name.clone(), input: block.input.clone(), output: String::new() };
            self.item(block.id.clone(), self.current_turn(), raw_ref, Metadata::ToolCall(metadata), Content::ToolCall(content))
        };
        // A run is kept only for a tracked item: nothing else could ever release it.
        if self.items.put(item.clone()) {
            if let Some(Metadata::Subagent(meta)) = &item.metadata {
                self.subagents.register(&block.id, meta.background);
            }
        }
        records(vec![item])
    }

    fn subagent_item(&mut self, block: &Block, raw_ref: String) -> Item {
        let read = || -> Read<_> {
            let input = Obj::parse(&block.input)?;
            let (name, description) = (input.str("subagent_type")?, input.str("description")?);
            Ok((name, description, input.bool("run_in_background")?, input.str("prompt")?))
        };
        // An unreadable input still records the subagent.
        let (name, description, background, prompt) = read().unwrap_or_default();
        let metadata = SubagentMetadata { status: PENDING.to_owned(), background, ..SubagentMetadata::default() };
        let redactor = self.redactor.as_ref();
        let (name, description) = (cut(redactor, &name, MAX_ID_BYTES), cut(redactor, &description, MAX_SUBAGENT_DESCRIPTION));
        let prompt = cut(redactor, &prompt, MAX_SUBAGENT_PROMPT);
        let content = SubagentContent { name, description, result: String::new(), prompt };
        self.item(block.id.clone(), self.current_turn(), raw_ref, Metadata::Subagent(metadata), Content::Subagent(content))
    }

    /// The plan item carries the whole list; every later call of the turn revises it.
    fn plan(&mut self, frame: &Frame<'_>, block: &Block) -> Observation {
        let read = || -> Read<_> {
            let input = Obj::parse(&block.input)?;
            let todos = input.get("todos").map(|raw| wire::objects(raw)).transpose()?.unwrap_or_default();
            todos
                .into_iter()
                .map(|todo| {
                    todo.str("activeForm")?;
                    Ok((todo.str("content")?, todo.str("status")?))
                })
                .collect::<Read<Vec<_>>>()
        };
        let Ok(todos) = read() else { return self.unsupported(&frame.env, "assistant/TodoWrite") };
        let current = todos.iter().rposition(|(_, status)| status == "in_progress").map_or(0, |i| i + 1);
        let metadata =
            PlanMetadata { steps: i64::try_from(todos.len()).unwrap_or(i64::MAX), current: i64::try_from(current).unwrap_or(i64::MAX) };
        let content = PlanContent { steps: todos.into_iter().map(|(content, _)| content).collect() };
        let turn = self.current_turn();
        let id = format!("{turn}-plan");
        if self.plan_id != id {
            self.items.remove(&self.plan_id);
            self.plan_id.clone_from(&id);
        }
        let revised = self.update(&id, |item| {
            item.metadata = Some(Metadata::Plan(metadata.clone()));
            item.content = Some(Content::Plan(content.clone()));
        });
        if let Some(update) = revised {
            return updates(vec![update]);
        }
        let item = self.item(id, turn, self.raw_ref(&frame.env), Metadata::Plan(metadata), Content::Plan(content));
        self.items.put(item.clone());
        records(vec![item])
    }
}
