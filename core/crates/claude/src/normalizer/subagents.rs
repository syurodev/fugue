//! Subagent runs. A subagent is first-class: its life is reported by task_started, task_progress
//! and task_notification frames matched by tool_use id, a background one answers its call with a
//! launch receipt, and an ended one can be resumed by task id under a new tool_use id. Released
//! items are remembered so that a late frame is dropped instead of reported.

use fugue_transcript::{Content, Item, Kind, Metadata, Redactor, SubagentMetadata};
use fugue_vendor_contract::{Activity, Asker, Observation, SubagentAsker, Update};

pub(super) use super::runs::Subagents;
use super::tools::{FAILED, PENDING, SUCCEEDED, UNKNOWN};
use super::{updates, Frame, Normalizer};
use crate::limits::{safe_id, MAX_ASKER_DESCRIPTION, MAX_ID_BYTES, MAX_RESUMABLE_RESULT, MAX_SUBAGENT_DESCRIPTION};
use crate::redact::cut;
use crate::vendor_text::sanitize_within;
use crate::wire::{Obj, Read};

/// The least run time, by the vendor's own counter, between two progress revisions.
const PROGRESS_INTERVAL: i64 = 5_000_000_000;
const RUNNING: &str = "running";

struct TaskFrame {
    task_id: String,
    /// The task id as the CLI wrote it: a request names its run by it.
    agent_id: String,
    description: String,
    tool_use_id: String,
    backgrounded: bool,
    status: String,
    summary: String,
    /// The report the run handed back, which `summary` only speaks of (auto mode).
    report: String,
    /// The call that report was sent by as a message of its own; empty when none was.
    sent: String,
    last_tool: String,
    tool_uses: i64,
    duration: i64,
}

fn read(redactor: &dyn Redactor, body: &Obj<'_>) -> Read<TaskFrame> {
    let usage = body.obj("usage")?;
    let clip = |s: String, max| cut(redactor, &s, max);
    Ok(TaskFrame {
        task_id: clip(body.str("task_id")?, MAX_ID_BYTES),
        agent_id: body.str("task_id")?,
        description: clip(body.str("description")?, MAX_ASKER_DESCRIPTION),
        tool_use_id: body.str("tool_use_id")?,
        backgrounded: body.bool("is_backgrounded")?,
        status: body.str("status")?,
        summary: clip(body.str("summary")?, MAX_RESUMABLE_RESULT),
        // A report of another shape is no report: the frame still ends the run.
        report: body
            .obj("handback_report")
            .and_then(|report| report.str("text"))
            .map(|text| sanitize_within(redactor, &text, MAX_RESUMABLE_RESULT))
            .unwrap_or_default(),
        sent: body
            .obj("handback_report")
            .and_then(|report| report.str("toolUseId"))
            .ok()
            .filter(|_| body.str("handback").is_ok_and(|by| by == "send"))
            .map(|call| clip(call, MAX_ID_BYTES))
            .unwrap_or_default(),
        last_tool: clip(body.str("last_tool_name")?, MAX_ID_BYTES),
        tool_uses: usage.int("tool_uses")?,
        duration: usage.int("duration_ms")?.saturating_mul(1_000_000),
    })
}

fn ended(status: &str) -> bool {
    matches!(status, SUCCEEDED | FAILED | "cancelled" | "unknown")
}

impl Normalizer {
    /// The item, run state and metadata of a tracked subagent.
    fn find(&self, id: &str) -> Option<SubagentMetadata> {
        match self.metadata(id) {
            Some(Metadata::Subagent(meta)) if self.is_kind(id, Kind::Subagent) && self.subagents.runs.contains_key(id) => {
                Some(meta.clone())
            }
            _ => None,
        }
    }

    /// Loads the subagent items a resumed session stored, so that a resume reopens them.
    pub fn seed_subagents(&mut self, items: &[Item]) {
        for item in items {
            self.remember(item.clone());
        }
    }

    /// Keeps a leaving subagent item, by task id, for a later resume.
    fn remember(&mut self, mut item: Item) {
        let Some(Metadata::Subagent(meta)) = &item.metadata else { return };
        if item.kind != Kind::Subagent || meta.task_id.is_empty() || !safe_id(&meta.task_id) {
            return;
        }
        let task = meta.task_id.clone();
        let redactor = self.redactor.as_ref();
        if let Some(Content::Subagent(content)) = &mut item.content {
            content.name = cut(redactor, &content.name, MAX_ID_BYTES);
            content.description = cut(redactor, &content.description, MAX_SUBAGENT_DESCRIPTION);
            content.result = cut(redactor, &content.result, MAX_RESUMABLE_RESULT);
        }
        let size = match &item.content {
            Some(Content::Subagent(c)) => c.name.len() + c.description.len() + c.result.len() + c.prompt.len(),
            _ => 0,
        };
        self.subagents.resumable.insert_sized(&task, item, size);
    }

    fn revise_subagent(&mut self, id: &str, meta: &SubagentMetadata, result: Option<&str>) -> Option<Update> {
        self.update(id, |item| {
            item.metadata = Some(Metadata::Subagent(meta.clone()));
            if let (Some(Content::Subagent(content)), Some(result)) = (&mut item.content, result) {
                result.clone_into(&mut content.result);
            }
        })
    }

    fn set_background_count(&mut self) {
        self.activity.background_agents = self.subagents.background();
    }

    /// The turn's live state ends; the subagents detached from it keep their count.
    pub(super) fn reset_activity(&mut self) {
        self.activity = Activity { background_agents: self.subagents.background(), ..Activity::default() };
    }

    /// A subagent's tool result. A launch receipt marks a background run and keeps it running; its
    /// text is never copied.
    pub(super) fn subagent_result(&mut self, id: &str, is_error: bool, receipt: bool, output: String, cut: bool) -> Option<Update> {
        let mut meta = self.find(id).filter(|meta| !ended(&meta.status))?;
        let run = self.subagents.runs.get_mut(id)?;
        if receipt && !is_error {
            run.background = true;
            self.set_background_count();
            if meta.background && meta.status == RUNNING {
                return None;
            }
            meta.background = true;
            meta.status = RUNNING.to_owned();
            return self.revise_subagent(id, &meta, None);
        }
        if run.background && !is_error {
            return None;
        }
        run.done = true;
        meta.status = if cut {
            UNKNOWN
        } else if is_error {
            FAILED
        } else {
            SUCCEEDED
        }
        .to_owned();
        let update = self.revise_subagent(id, &meta, Some(&output));
        self.release_subagent(id);
        self.set_background_count();
        update
    }

    /// The subagent a task frame is about; `true` when this frame resumes an ended one.
    fn subagent_for(&mut self, subtype: &str, frame: &TaskFrame) -> (String, bool) {
        if let Some(original) = self.subagents.alias.get(&frame.tool_use_id) {
            return (original.clone(), false);
        }
        if subtype == "task_started" {
            if let Some(original) = self.reopen(frame) {
                return (original, true);
            }
        }
        (frame.tool_use_id.clone(), false)
    }

    /// Revives the ended subagent of the frame's task. A tool_use id that names a live subagent is
    /// a first launch, never a resume.
    fn reopen(&mut self, frame: &TaskFrame) -> Option<String> {
        if frame.task_id.is_empty() || self.is_kind(&frame.tool_use_id, Kind::Subagent) || !safe_id(&frame.tool_use_id) {
            return None;
        }
        let item = self.subagents.resumable.take(&frame.task_id)?;
        let id = item.id.clone();
        let (steps, duration) = match &item.metadata {
            Some(Metadata::Subagent(meta)) => (meta.steps, meta.duration),
            _ => (0, 0),
        };
        if !self.items.put(item.clone()) {
            self.remember(item);
            return None;
        }
        // A resumed run is detached from its call: it must outlive the lead's result.
        self.subagents.register(&id, true);
        let run = self.subagents.runs.get_mut(&id)?;
        (run.base_steps, run.base_duration) = (steps, duration);
        if frame.tool_use_id != id {
            frame.tool_use_id.clone_into(&mut run.alias);
            self.subagents.alias.insert(frame.tool_use_id.clone(), id.clone());
        }
        Some(id)
    }

    /// Records on the SendMessage call which subagent it brought back. No other call may be
    /// relabelled by the frame.
    fn link_resume(&mut self, call: &str, subagent: &str) -> Option<Update> {
        match self.metadata(call) {
            Some(Metadata::ToolCall(meta)) if meta.tool_name == "SendMessage" => {}
            _ => return None,
        }
        self.update(call, |item| {
            if let Some(Metadata::ToolCall(meta)) = &mut item.metadata {
                subagent.clone_into(&mut meta.resumes);
            }
        })
    }

    /// Who a request that names the run `agent_id` comes from. A run that ended asks nothing.
    pub(super) fn asker(&self, agent_id: &str) -> Asker {
        if agent_id.is_empty() {
            return Asker::Lead;
        }
        let Some(agent) = self.subagents.agents.get(agent_id) else {
            return if self.subagents.gone.has(agent_id) { Asker::EndedSubagent } else { Asker::UnknownSubagent };
        };
        let live = self.subagents.runs.get(&agent.owner).is_some_and(|run| !run.done);
        let Some(item) = self.items.get(&agent.owner).filter(|item| live && !item.turn_id.is_empty()) else {
            return Asker::EndedSubagent;
        };
        let description = match &item.content {
            Some(Content::Subagent(content)) if agent.description.is_empty() => {
                cut(self.redactor.as_ref(), &content.description, MAX_ASKER_DESCRIPTION)
            }
            _ => agent.description.clone(),
        };
        Asker::Subagent(SubagentAsker { agent_id: agent_id.to_owned(), turn_id: item.turn_id.clone(), description })
    }

    pub(super) fn task_frame(&mut self, frame: &Frame<'_>) -> Observation {
        let subtype = frame.env.subtype.as_str();
        let Ok(task) = read(self.redactor.as_ref(), &frame.body) else {
            let label = format!("system/{subtype}");
            return self.unsupported(&frame.env, &label);
        };
        if subtype == "task_notification" {
            self.subagents.unbind(&task.agent_id);
        }
        let (id, resumed) = self.subagent_for(subtype, &task);
        let found = self.find(&id).filter(|m| resumed || !ended(&m.status));
        if subtype == "task_started" {
            self.subagents.gone.take(&task.agent_id);
            // A nested run is no item of its own: the run that owns it answers for it.
            let owner = found.as_ref().map(|_| id.clone()).or_else(|| self.owning_subagent(&task.tool_use_id));
            if let Some(owner) = owner {
                self.subagents.bind(&task.agent_id, &owner, task.description.clone());
            }
        }
        // A frame naming no subagent (a background shell, an earlier process) changes nothing.
        let Some(mut meta) = found else { return Observation::default() };
        let Some(run) = self.subagents.runs.get_mut(&id) else { return Observation::default() };
        let update = match subtype {
            "task_started" => {
                run.background |= task.backgrounded;
                meta.status = RUNNING.to_owned();
                meta.task_id.clone_from(&task.task_id);
                meta.background = run.background;
                meta.report_sent.clear();
                self.revise_subagent(&id, &meta, None)
            }
            "task_progress" => {
                if run.mark.is_some_and(|mark| task.duration.saturating_sub(mark) < PROGRESS_INTERVAL) {
                    return Observation::default();
                }
                let steps = run.base_steps.saturating_add(task.tool_uses);
                let duration = run.base_duration.saturating_add(task.duration);
                if meta.status == RUNNING
                    && meta.steps == steps
                    && meta.duration == duration
                    && (task.last_tool.is_empty() || meta.tool_name == task.last_tool)
                {
                    return Observation::default();
                }
                run.mark = Some(task.duration);
                meta.status = RUNNING.to_owned();
                (meta.steps, meta.duration) = (steps, duration);
                if !task.last_tool.is_empty() {
                    meta.tool_name.clone_from(&task.last_tool);
                }
                self.revise_subagent(&id, &meta, None)
            }
            _ => {
                run.done = true;
                meta.status = match task.status.as_str() {
                    "completed" => SUCCEEDED,
                    "stopped" => "cancelled",
                    _ => FAILED,
                }
                .to_owned();
                meta.steps = run.base_steps.saturating_add(task.tool_uses);
                meta.duration = run.base_duration.saturating_add(task.duration);
                // A call whose words the frame does not hold leaves the run as it was.
                meta.report_sent = if task.report.is_empty() { String::new() } else { task.sent.clone() };
                let result = if task.report.is_empty() { &task.summary } else { &task.report };
                self.revise_subagent(&id, &meta, Some(result))
            }
        };
        if self.subagents.runs.get(&id).is_some_and(|run| run.done) {
            self.release_subagent(&id);
        }
        self.set_background_count();
        let mut revised: Vec<Update> = update.into_iter().collect();
        if resumed {
            revised.extend(self.link_resume(&task.tool_use_id, &id));
        }
        updates(revised)
    }

    /// Background subagents still running when the stream ends died with the process.
    pub(super) fn abandoned_subagents(&mut self) -> Vec<Update> {
        let mut ids: Vec<String> = self.subagents.runs.keys().cloned().collect();
        ids.sort_unstable();
        let mut revised = Vec::new();
        for id in ids {
            let Some(mut meta) = self.find(&id).filter(|m| !ended(&m.status)) else { continue };
            let Some(run) = self.subagents.runs.get_mut(&id).filter(|run| run.background) else { continue };
            run.done = true;
            meta.status = UNKNOWN.to_owned();
            revised.extend(self.revise_subagent(&id, &meta, None));
            self.release_subagent(&id);
        }
        revised
    }

    pub(super) fn release_tool_call(&mut self, id: &str) {
        if let Some(Metadata::ToolCall(meta)) = self.metadata(id) {
            let owner = meta.task_id.clone();
            self.subagents.disown(&owner, id);
        }
        self.items.remove(id);
        self.subagents.parents.remove(id);
        self.released.add(id);
    }

    /// Forgets a subagent, its run and its nested calls; the item stays in the resume memory.
    fn release_subagent(&mut self, id: &str) {
        if let Some(run) = self.subagents.remove(id) {
            // A call the run never got a result for did not end as far as anyone knows.
            let mut open: Vec<&String> = run
                .children
                .iter()
                .filter(|child| matches!(self.metadata(child), Some(Metadata::ToolCall(call)) if call.status == PENDING))
                .collect();
            open.sort_unstable();
            for child in open {
                let update = self.update(child, |item| {
                    if let Some(Metadata::ToolCall(call)) = &mut item.metadata {
                        UNKNOWN.clone_into(&mut call.status);
                    }
                });
                self.subagents.orphaned.extend(update);
            }
            for child in &run.children {
                self.items.remove(child);
                self.subagents.parents.remove(child);
            }
            self.subagents.alias.remove(&run.alias);
        }
        if let Some(item) = self.items.remove(id) {
            self.remember(item);
        }
        self.subagents.events.remove(id);
        self.subagents.parents.remove(id);
        self.released.add(id);
    }

    /// The turn end drops its unanswered tool calls and every subagent that is not a running
    /// background run.
    pub(super) fn release_turn(&mut self) {
        for id in self.items.ids() {
            let ends = match self.items.get(&id) {
                Some(item) if item.kind == Kind::Subagent => self.subagents.runs.get(&id).is_none_or(|run| !run.background || run.done),
                Some(Item { kind: Kind::ToolCall, metadata: Some(Metadata::ToolCall(meta)), .. }) => {
                    meta.task_id.is_empty() || !self.subagents.runs.contains_key(&meta.task_id)
                }
                _ => false,
            };
            if !ends {
                continue;
            }
            if self.is_kind(&id, Kind::Subagent) {
                self.release_subagent(&id);
            } else {
                self.release_tool_call(&id);
            }
        }
    }
}
