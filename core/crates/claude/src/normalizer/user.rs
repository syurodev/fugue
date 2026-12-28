//! user frames: replayed sends and steers, tool results, the compaction summary, the interrupt
//! echo and the output of a local slash command; and the compaction boundary they follow.

use fugue_transcript::{Content, FileChangeContent, FileChangeMetadata, Item, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{Observation, SteerReport, Update};
use serde_json::value::RawValue;

use super::system::DENIED;
use super::tools::{FAILED, SUCCEEDED, UNKNOWN};
use super::{notice_text, records, revise, updates, Envelope, Frame, Normalizer, INFO, WARNING};
use crate::limits::{safe_id, MAX_BLOCKS};
use crate::redact::cut;
use crate::wire::{self, Obj, Read};

const COMPACTED: &str = "Context compacted";
/// The summary kept in memory; the views cut further.
const MAX_SUMMARY_BYTES: usize = 64 * 1024;
/// The CLI's own echo of an interrupt; the second is the one for a turn stopped during a tool call.
const INTERRUPT_MARKERS: [&str; 2] = ["[Request interrupted by user]", "[Request interrupted by user for tool use]"];

pub(super) struct ToolResult<'a> {
    pub(super) tool_use_id: String,
    pub(super) content: Option<&'a RawValue>,
    pub(super) is_error: bool,
}

struct User<'a> {
    uuid: String,
    replay: bool,
    synthetic: bool,
    content: Option<&'a RawValue>,
    /// The result says the tool only launched a background agent.
    receipt: bool,
}

fn read<'a>(body: &Obj<'a>) -> Read<User<'a>> {
    let message = body.obj("message")?;
    message.str("role")?;
    let receipt = || -> Read<bool> {
        let shape = body.obj("tool_use_result")?;
        let (is_async, status) = (shape.bool("isAsync")?, shape.str("status")?);
        Ok(is_async || status == "async_launched")
    };
    Ok(User {
        uuid: body.str("uuid")?,
        replay: body.bool("isReplay")?,
        synthetic: body.bool("isSynthetic")?,
        content: message.raw("content"),
        receipt: receipt().unwrap_or(false),
    })
}

/// Only the tool_result blocks; anything else unreadable is none. The flag says that blocks over
/// the cap were left out.
pub(super) fn tool_results(content: Option<&RawValue>) -> (Vec<ToolResult<'_>>, bool) {
    let read = |raw| -> Read<Vec<ToolResult<'_>>> {
        wire::objects(raw)?
            .into_iter()
            .map(|b| Ok(ToolResult { tool_use_id: b.str("tool_use_id")?, content: b.get("content"), is_error: b.bool("is_error")? }))
            .collect()
    };
    let mut blocks = content.and_then(|raw| read(raw).ok()).unwrap_or_default();
    blocks.retain(|b| !b.tool_use_id.is_empty());
    let cut = blocks.len() > MAX_BLOCKS;
    blocks.truncate(MAX_BLOCKS);
    (blocks, cut)
}

/// `(type, text)` of each block of an array content.
fn parts(raw: &RawValue) -> Read<Vec<(String, String)>> {
    wire::objects(raw)?.into_iter().map(|p| Ok((p.str("type")?, p.str("text")?))).collect()
}

/// A result's content: a bare string or text blocks.
pub(super) fn result_text(content: Option<&RawValue>) -> String {
    let Some(raw) = content else { return String::new() };
    wire::string(raw)
        .unwrap_or_else(|_| parts(raw).map(|p| p.into_iter().map(|(_, text)| text).collect::<Vec<_>>().join("\n")).unwrap_or_default())
}

/// The texts of a message that holds nothing but text.
fn user_texts(content: Option<&RawValue>) -> Option<Vec<String>> {
    let raw = content?;
    if raw.get() == "null" {
        return Some(vec![String::new()]);
    }
    if let Ok(text) = wire::string(raw) {
        return Some(vec![text]);
    }
    let parts = parts(raw).ok()?;
    parts.into_iter().map(|(kind, text)| (kind == "text").then_some(text)).collect()
}

fn is_interrupt_echo(content: Option<&RawValue>) -> bool {
    content
        .and_then(|raw| parts(raw).ok())
        .is_some_and(|p| matches!(&p[..], [(kind, text)] if kind == "text" && INTERRUPT_MARKERS.contains(&text.as_str())))
}

/// One bare string wrapped in the stdout tags; a content array, which is how the user's own text is
/// sent, never matches.
fn local_output(content: Option<&RawValue>) -> Option<String> {
    let text = wire::string(content?).ok()?;
    let body = text.trim().strip_prefix("<local-command-stdout>")?.strip_suffix("</local-command-stdout>")?;
    Some(body.to_owned())
}

/// The file_change item of a successful Edit, Write or MultiEdit, from the recorded input.
fn file_change(item: &Item, is_error: bool) -> Option<Item> {
    let (Some(Metadata::ToolCall(meta)), Some(Content::ToolCall(content))) = (&item.metadata, &item.content) else { return None };
    if is_error || !matches!(meta.tool_name.as_str(), "Edit" | "Write" | "MultiEdit") {
        return None;
    }
    let change = crate::diff::file_change(&meta.tool_name, &content.input)?;
    let metadata =
        FileChangeMetadata { change: change.change.to_owned(), added: change.added, removed: change.removed, ..Default::default() };
    let content = FileChangeContent { path: change.path, old_path: String::new(), diff: change.diff };
    Some(Item {
        id: format!("{}-file", item.id),
        session_id: item.session_id.clone(),
        turn_id: item.turn_id.clone(),
        kind: Kind::FileChange,
        raw_ref: item.raw_ref.clone(),
        metadata: Some(Metadata::FileChange(metadata)),
        content: Some(Content::FileChange(content)),
        ..Item::default()
    })
}

impl Normalizer {
    pub(super) fn user(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(user) = read(&frame.body) else { return self.unsupported(&frame.env, &frame.env.label()) };
        // The CLI's own echoes are no replay: a message the user wrote in the same words is one.
        if !user.replay && is_interrupt_echo(user.content) {
            return Observation::default();
        }
        if let Some(output) = local_output(user.content) {
            return self.local_command_echo(&frame.env, &output);
        }
        // Only text is a summary: a frame with anything else leaves the awaited one to come.
        if let Some(texts) = user.synthetic.then(|| user_texts(user.content)).flatten() {
            if std::mem::take(&mut self.summary_due) {
                return self.compact_summary(&frame.env, &texts);
            }
            // Another message the CLI wrote itself: no summary, and nobody typed it.
            self.note_unshown(&frame.body);
            return Observation::default();
        }
        if user.replay {
            return self.replay(&frame.env, &user.uuid);
        }
        let (results, dropped) = tool_results(user.content);
        if results.is_empty() {
            return self.unsupported(&frame.env, &frame.env.label());
        }
        let mut observation = Observation::default();
        for result in &results {
            let cut = self.cut_for_send(&frame.body, &result.tool_use_id);
            let mapped = self.tool_result(&frame.env, result, user.receipt, cut);
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        if dropped {
            let mapped = self.unsupported(&frame.env, "user/too_many_blocks");
            observation.records.extend(mapped.records);
            observation.updates.extend(mapped.updates);
        }
        observation
    }

    fn replay(&mut self, env: &Envelope, uuid: &str) -> Observation {
        if let Some(turn) = self.send_turns.take(uuid) {
            if self.vendor_turn.is_empty() {
                return Observation::default();
            }
            self.vendor_turn.clear();
            let content = NoticeContent { text: "send absorbed into vendor turn".to_owned(), ..Default::default() };
            let mut item = self.notice(env, INFO, "absorbed_into_vendor_turn", content);
            item.turn_id = turn;
            return records(vec![item]);
        }
        self.steer_taken(env, uuid)
    }

    /// The turn the vendor takes a steered message of `target` in: that one, or one of its own when it is over.
    fn taking_turn(&self, uuid: &str, target: &str) -> String {
        if self.turn_finished.contains(target) && safe_id(uuid) {
            format!("vendor-{uuid}")
        } else {
            target.to_owned()
        }
    }

    /// The `started` of a steered message says where it stands. Its replay, which follows, says the rest.
    pub(super) fn steer_started(&mut self, uuid: &str) -> Observation {
        let Some(target) = self.steer_turns.get_mut(uuid).map(|turn| turn.clone()) else { return Observation::default() };
        self.message_started(uuid);
        self.message_taken(&target);
        let report = SteerReport { token: uuid.to_owned(), taken: Some(self.taking_turn(uuid, &target)) };
        Observation { steer: Some(report), ..Observation::default() }
    }

    /// The replay of a steered message: the vendor took it.
    fn steer_taken(&mut self, env: &Envelope, uuid: &str) -> Observation {
        let Some(target) = self.steer_turns.take(uuid) else { return Observation::default() };
        self.message_taken(&target);
        let finished = self.turn_finished.contains(&target);
        if !self.steer_turns.values().any(|t| *t == target) {
            self.turn_finished.remove(&target);
        }
        let report = |turn: String| Some(SteerReport { token: uuid.to_owned(), taken: Some(turn) });
        if !finished || !safe_id(uuid) {
            return Observation { steer: report(target), ..Observation::default() };
        }
        self.vendor_turn = format!("vendor-{uuid}");
        let content = NoticeContent { text: "vendor opened separate turn for late steer".to_owned(), ..Default::default() };
        let mut observation = records(vec![self.notice(env, INFO, "late_steer", content)]);
        observation.steer = report(self.vendor_turn.clone());
        observation
    }

    /// The end of a steered message's command, when no replay took it: it was taken. It stands in the turn it was sent
    /// into, also when that one is over: a turn opened here would get no result, and the next send's would end it.
    pub(super) fn steer_completed(&mut self, uuid: &str) -> Observation {
        self.steer_over(uuid, true)
    }

    /// The vendor will never take a steered message it has not taken yet.
    pub(super) fn steer_dropped(&mut self, uuid: &str) -> Observation {
        self.steer_over(uuid, false)
    }

    /// Forgets a steer the vendor says no more of.
    fn steer_over(&mut self, uuid: &str, taken: bool) -> Observation {
        let Some(target) = self.steer_turns.take(uuid) else { return Observation::default() };
        if !self.steer_turns.values().any(|t| *t == target) {
            self.turn_finished.remove(&target);
        }
        if taken {
            self.message_taken(&target);
        }
        let turn_end = self.none_left(&target).then(|| self.end_without_messages(&target));
        let report = SteerReport { token: uuid.to_owned(), taken: taken.then_some(target) };
        Observation { steer: Some(report), turn_end, ..Observation::default() }
    }

    /// Resolves the pending item of a tool_use id.
    /// `cut` is the host's words for a call the CLI ended for a waiting message; they stand for the CLI's own.
    fn tool_result(&mut self, env: &Envelope, result: &ToolResult<'_>, receipt: bool, cut: Option<&str>) -> Observation {
        let id = &result.tool_use_id;
        let Some(kind) = self.items.get(id).map(|item| item.kind) else {
            if self.released.has(id) {
                return Observation::default();
            }
            return self.unsupported(env, "user/tool_result");
        };
        let output = cut.map_or_else(|| result_text(result.content), str::to_owned);
        match kind {
            Kind::Subagent => updates(self.subagent_result(id, result.is_error, receipt, output, cut.is_some()).into_iter().collect()),
            Kind::ToolCall => {
                let update = self.tool_update(id, result.is_error, output, cut.is_some());
                let records = self.items.get(id).and_then(|item| file_change(item, result.is_error)).into_iter().collect();
                self.release_tool_call(id);
                Observation { records, updates: update.into_iter().collect(), ..Observation::default() }
            }
            _ => Observation::default(),
        }
    }

    pub(super) fn tool_update(&mut self, id: &str, is_error: bool, output: String, cut: bool) -> Option<Update> {
        self.update(id, |item| {
            // A denial keeps its status: the CLI refused to run the tool.
            if let Some(Metadata::ToolCall(meta)) = &mut item.metadata {
                if meta.status != DENIED {
                    meta.status = if cut {
                        UNKNOWN
                    } else if is_error {
                        FAILED
                    } else {
                        SUCCEEDED
                    }
                    .to_owned();
                }
            }
            if let Some(Content::ToolCall(content)) = &mut item.content {
                if !output.is_empty() {
                    content.output = output;
                }
            }
        })
    }

    pub(super) fn file_change_of(&self, id: &str, is_error: bool) -> Option<Item> {
        self.items.get(id).and_then(|item| file_change(item, is_error))
    }

    /// The running "compacting" notice becomes the compacted row: one row per compaction.
    pub(super) fn compact_boundary(&mut self, frame: &Frame<'_>) -> Observation {
        let read = frame.body.obj("compact_metadata").and_then(|m| m.int("pre_tokens"));
        let Ok(tokens) = read else { return self.unsupported(&frame.env, "system/compact_boundary") };
        self.summary_due = true;
        let headline = if tokens > 0 { format!("{COMPACTED} ({tokens} tokens before)") } else { COMPACTED.to_owned() };
        // The compaction that reported its success, else the one still running.
        let running = self.status.as_ref().is_some_and(|(_, status)| status == "compacting");
        let open =
            self.compacted.take_if(|item| unbounded(item)).or_else(|| running.then(|| self.status.take()).flatten().map(|(item, _)| item));
        if let Some(mut item) = open {
            let update = revise(&mut item, |next| {
                next.metadata = Some(Metadata::Notice(notice_metadata(INFO, "compacted")));
                next.content = Some(notice_text(headline));
            });
            self.compacted = Some(item);
            return updates(vec![update]);
        }
        let item = self.notice(&frame.env, INFO, "compacted", NoticeContent { text: headline, ..Default::default() });
        self.compacted = Some(item.clone());
        records(vec![item])
    }

    /// The CLI says how a compaction ended before it sends the boundary: a success keeps the row for that one.
    pub(super) fn compaction_result(&mut self, result: &str, error: &str) -> Vec<Update> {
        if result.is_empty() || !self.status.as_ref().is_some_and(|(_, status)| status == "compacting") {
            return Vec::new();
        }
        if result != "success" {
            let reason = match crate::vendor_text::sanitize(self.redactor.as_ref(), error) {
                // What the CLI says of a Stop.
                said if said.contains("Request was aborted") => "Compaction stopped.".to_owned(),
                said => said,
            };
            return self.failed_compaction(&reason);
        }
        self.compacted = self.status.take().map(|(item, _)| item);
        Vec::new()
    }

    /// A compaction that succeeded and got no boundary is finished all the same.
    pub(super) fn unbounded_compaction(&mut self) -> Vec<Update> {
        let Some(item) = self.compacted.as_mut().filter(|item| unbounded(item)) else { return Vec::new() };
        vec![revise(item, |next| {
            next.metadata = Some(Metadata::Notice(notice_metadata(INFO, "compacted")));
            next.content = Some(notice_text(COMPACTED));
        })]
    }

    /// The running row says why it did not finish, and stays known: the CLI answers with the reason once more.
    fn failed_compaction(&mut self, reason: &str) -> Vec<Update> {
        let Some((mut item, _)) = self.status.take_if(|(_, status)| status == "compacting") else { return Vec::new() };
        let text = if reason.is_empty() { "Compaction did not finish" } else { reason };
        let update = revise(&mut item, |next| {
            next.metadata = Some(Metadata::Notice(notice_metadata(WARNING, "compact_failed")));
            next.content = Some(notice_text(text));
        });
        // A summary still awaited belongs to the row of its own boundary.
        self.compacted = if self.summary_due { self.compacted.take() } else { Some(item) };
        vec![update]
    }

    /// Whether `turn` has a failed compaction whose answer is still to come; it is asked once.
    pub(super) fn repeats_a_failed_compaction(&mut self, turn: &str) -> bool {
        let failed = |item: &mut Item| {
            matches!(&item.metadata, Some(Metadata::Notice(metadata)) if metadata.code == "compact_failed")
                && (item.turn_id.is_empty() || item.turn_id == turn)
        };
        self.compacted.take_if(failed).is_some()
    }

    /// A compacting notice the stream never finished must not run forever.
    pub(super) fn abandoned_compaction(&mut self) -> Vec<Update> {
        let mut updates = self.unbounded_compaction();
        updates.extend(self.failed_compaction(""));
        updates
    }

    /// The CLI's own summary becomes the body of this turn's compacted notice, or of the one that waits for a turn.
    fn compact_summary(&mut self, env: &Envelope, texts: &[String]) -> Observation {
        let joined = texts.join("\n");
        let summary = cut(self.redactor.as_ref(), &joined, MAX_SUMMARY_BYTES);
        let turn = self.current_turn();
        if let Some(item) = self.compacted.as_mut().filter(|item| item.turn_id.is_empty() || item.turn_id == turn) {
            let headline = match &item.content {
                Some(Content::Notice(c)) => c.text.split("\n\n").next().unwrap_or(COMPACTED).to_owned(),
                _ => COMPACTED.to_owned(),
            };
            let text = format!("{headline}\n\n{summary}");
            return updates(vec![revise(item, |next| next.content = Some(notice_text(text)))]);
        }
        let text = format!("{COMPACTED}\n\n{summary}");
        let item = self.notice(env, INFO, "compacted", NoticeContent { text, ..Default::default() });
        self.compacted = Some(item.clone());
        records(vec![item])
    }

    /// The echo of a local command's output; after a compaction of this turn it only repeats it.
    fn local_command_echo(&mut self, env: &Envelope, output: &str) -> Observation {
        if self.compacted.as_ref().is_some_and(|item| item.turn_id == self.active_turn_id()) {
            return Observation::default();
        }
        let text = crate::vendor_text::sanitize(self.redactor.as_ref(), output);
        if text.is_empty() {
            return Observation::default();
        }
        self.system_notice(env, INFO, "local_command_output", text)
    }
}

/// A row that still reads as running: its success was reported and its boundary has not come.
fn unbounded(item: &Item) -> bool {
    matches!(&item.metadata, Some(Metadata::Notice(metadata)) if metadata.code == "status")
}

fn notice_metadata(level: &str, code: &str) -> NoticeMetadata {
    NoticeMetadata { level: level.to_owned(), code: code.to_owned(), ..NoticeMetadata::default() }
}
