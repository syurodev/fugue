//! One state machine per session: every stdout line becomes transcript records, updates and
//! session observations. It writes no storage, reads no clock and never panics on vendor output.
//! An event it does not map becomes a notice(unsupported_event), never a silent drop.

mod activity;
mod answer;
mod compaction;
mod control;
mod cut_off;
pub(crate) mod grant;
mod held;
mod hooks;
mod inbound;
mod made;
mod nested;
mod notices;
mod peer;
mod result;
mod runs;
mod seen;
mod send_now;
mod stream;
mod subagents;
mod system;
mod tools;
mod user;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_process::MAX_FRAME_SIZE;
use fugue_transcript::{Content, Item, Kind, Metadata, NoticeContent, NoticeMetadata, Redactor};
use fugue_vendor_contract::{Activity, Init, Observation, SlashCommand, Update};

use crate::limits::*;
use crate::redact::cut;
use crate::tracked::{Items, Recent, Released};
use crate::wire::{Obj, Read};
use made::{notice_text, records, updates};

pub(crate) const INFO: &str = "info";
pub(crate) const WARNING: &str = "warning";

/// The routing fields every frame may carry.
struct Envelope {
    kind: String,
    subtype: String,
    uuid: String,
    parent_tool_use_id: String,
}

impl Envelope {
    fn read(frame: &Obj<'_>) -> Read<Self> {
        for unused in ["session_id", "task_id", "tool_use_id"] {
            frame.str(unused)?;
        }
        Ok(Self {
            kind: frame.str("type")?,
            subtype: frame.str("subtype")?,
            uuid: frame.str("uuid")?,
            parent_tool_use_id: frame.str("parent_tool_use_id")?,
        })
    }

    fn label(&self) -> String {
        if self.subtype.is_empty() {
            self.kind.clone()
        } else {
            format!("{}/{}", self.kind, self.subtype)
        }
    }
}

/// A frame and its envelope.
struct Frame<'a> {
    env: Envelope,
    body: Obj<'a>,
}

/// One session's stream state. The session calls [`Normalizer::begin_turn`] with the turn id it
/// minted before it sends the user line; the result event closes the turn.
pub struct Normalizer {
    redactor: Arc<dyn Redactor>,
    session: String,
    turn: String,
    previous_turn: String,
    vendor_turn: String,
    /// Until the host has sent something or the CLI has streamed a message, output without a turn
    /// is startup output. History a resume might repeat is never streamed.
    live: bool,
    /// The turn the last result ended.
    last_turn: String,
    send_turns: Recent<String>,
    steer_turns: Recent<String>,
    turn_finished: HashSet<String>,
    items: Items,
    counters: Recent<u64>,
    released: Released,
    plan_id: String,
    streams: stream::Streams,
    unsupported: HashMap<String, (Item, u64)>,
    published: HashSet<String>,
    published_turn: String,
    init: Option<Init>,
    terminal_commands: Vec<String>,
    command_descriptions: HashMap<String, String>,
    nested: u64,
    line: u64,
    hooks: HashMap<String, hooks::HookRun>,
    held: held::Held,
    activity: Activity,
    reported: Activity,
    compacted: Option<Item>,
    /// A compaction boundary was read and its summary not yet.
    summary_due: bool,
    status: Option<(Item, String)>,
    retry: Option<(Item, u64)>,
    control_answers: Recent<String>,
    subagents: subagents::Subagents,
    inbound: inbound::Inbound,
    auth_failed: bool,
    plan_exhausted: bool,
    send_now: send_now::Mark,
}

impl Normalizer {
    /// The state of a new session. `redactor` masks every cleartext field that leaves; item content
    /// and live partial text leave as written, for the sealed store and the redacting views.
    pub fn new(session_id: &str, redactor: Arc<dyn Redactor>) -> Self {
        Self {
            redactor,
            session: session_id.to_owned(),
            turn: String::new(),
            previous_turn: String::new(),
            vendor_turn: String::new(),
            live: false,
            last_turn: String::new(),
            send_turns: Recent::new(MAX_PENDING_INPUTS),
            steer_turns: Recent::new(fugue_vendor_contract::MAX_WAITING_STEERS),
            turn_finished: HashSet::new(),
            items: Items::default(),
            counters: Recent::new(MAX_MESSAGE_COUNTERS),
            released: Released::default(),
            plan_id: String::new(),
            streams: stream::Streams::default(),
            unsupported: HashMap::new(),
            published: HashSet::new(),
            published_turn: String::new(),
            init: None,
            terminal_commands: Vec::new(),
            command_descriptions: HashMap::new(),
            nested: 0,
            line: 0,
            hooks: HashMap::new(),
            held: held::Held::default(),
            activity: Activity::default(),
            reported: Activity::default(),
            compacted: None,
            summary_due: false,
            status: None,
            retry: None,
            control_answers: Recent::with_budget(MAX_CONTROL_ANSWERS, MAX_CONTROL_ANSWER_BYTES),
            subagents: subagents::Subagents::default(),
            inbound: inbound::Inbound::default(),
            auth_failed: false,
            plan_exhausted: false,
            send_now: send_now::Mark::default(),
        }
    }

    /// Records the uuid of a message sent for a turn.
    pub fn register_send(&mut self, turn_id: &str, uuid: &str) {
        self.send_turns.insert(uuid, turn_id.to_owned());
    }

    /// Forgets a send whose write failed.
    pub fn unregister_send(&mut self, uuid: &str) {
        self.send_turns.take(uuid);
    }

    /// Records the uuid of a message sent into a running turn.
    pub fn register_steer(&mut self, turn_id: &str, uuid: &str) {
        self.steer_turns.insert(uuid, turn_id.to_owned());
        // A turn whose steers were all evicted awaits none.
        let pending = &self.steer_turns;
        self.turn_finished.retain(|turn| pending.values().any(|t| t == turn));
    }

    /// Forgets a steer whose write failed.
    pub fn unregister_steer(&mut self, uuid: &str) {
        self.steer_turns.take(uuid);
    }

    /// Activates a turn, right before its message is sent.
    pub fn begin_turn(&mut self, turn_id: &str) {
        self.previous_turn = std::mem::replace(&mut self.turn, turn_id.to_owned());
        self.live = true;
        self.turn_finished.remove(turn_id);
    }

    /// Restores the turn that was active before [`Normalizer::begin_turn`].
    pub fn rollback_turn(&mut self) {
        self.turn = std::mem::take(&mut self.previous_turn);
        self.vendor_turn.clear();
    }

    /// The turn new items are attributed to; empty when there is none.
    pub fn active_turn_id(&self) -> &str {
        if self.vendor_turn.is_empty() {
            &self.turn
        } else {
            &self.vendor_turn
        }
    }

    fn current_turn(&self) -> String {
        self.active_turn_id().to_owned()
    }

    /// The vendor's latest slash command list, terminal-only commands hidden.
    pub fn slash_commands(&self) -> Vec<SlashCommand> {
        let mut commands = self.init.as_ref().map(|i| i.slash_commands.clone()).unwrap_or_default();
        for command in &mut commands {
            crate::redact::command(self.redactor.as_ref(), command);
        }
        commands
    }

    /// Maps one stream-json line. A line that is no JSON object, is over the frame limit or nests
    /// too deep is a protocol violation; anything else maps to an observation.
    pub fn normalize(&mut self, line: &[u8]) -> Result<Observation, Error> {
        let text = self.text_of(line)?;
        let frame = Obj::parse(&text).and_then(|body| Ok(Frame { env: Envelope::read(&body)?, body })).map_err(|_| self.refused())?;
        let before = self.vendor_turn.clone();
        let mut observation = if frame.env.parent_tool_use_id.is_empty() { self.top(&frame) } else { self.nested(&frame) };
        observation.own_turn = (self.vendor_turn != before).then(|| self.vendor_turn.clone()).filter(|turn| !turn.is_empty());
        observation.ended_agents = std::mem::take(&mut self.subagents.ended);
        // A result has cleared its turn by now: what waited for that one still goes into it.
        let turn = observation.turn_end.as_ref().map_or_else(|| self.current_turn(), |end| end.turn_id.clone());
        self.settle(&mut observation, &turn);
        crate::redact::observation(self.redactor.as_ref(), &mut observation);
        Ok(observation)
    }

    fn refused(&self) -> Error {
        Error::new(Code::InvalidArgument, format!("claude stream line {} is not JSON", self.line))
    }

    /// The text of the next line, bounded in size and nesting.
    fn text_of<'a>(&mut self, line: &'a [u8]) -> Result<Cow<'a, str>, Error> {
        self.line += 1;
        if line.len() > MAX_FRAME_SIZE {
            return Err(self.refused());
        }
        let text = String::from_utf8_lossy(line);
        if !crate::wire::depth_ok(&text) {
            return Err(self.refused());
        }
        Ok(text)
    }

    /// Called once when the stream ends: what was still open is settled.
    pub fn finish(&mut self) -> Observation {
        let mut observation = Observation { records: self.abandoned_hooks(), ..Observation::default() };
        observation.records.extend(self.cut_off_records());
        observation.updates = self.abandoned_compaction();
        observation.updates.extend(self.abandoned_subagents());
        observation.ended_agents = std::mem::take(&mut self.subagents.ended);
        self.activity = Activity::default();
        self.report_activity(&mut observation);
        self.settle_at_end(&mut observation);
        crate::redact::observation(self.redactor.as_ref(), &mut observation);
        observation
    }

    fn top(&mut self, frame: &Frame<'_>) -> Observation {
        let mut observation = self.dispatch(frame);
        self.clear_activity_on_output(frame, observation.partial.is_some());
        observation.updates.append(&mut self.subagents.orphaned);
        self.report_activity(&mut observation);
        observation
    }

    fn dispatch(&mut self, frame: &Frame<'_>) -> Observation {
        match frame.env.kind.as_str() {
            "command_lifecycle" => self.command_lifecycle(frame),
            // Progress ticks of a recorded call, and text a model wrote about the turn.
            "tool_progress" | "tool_use_summary" | "prompt_suggestion" => Observation::default(),
            "conversation_reset" => self.conversation_reset(&frame.env),
            "auth_status" => self.auth_status(frame),
            "system" => self.system(frame),
            "assistant" => self.assistant(frame),
            "user" => self.user(frame),
            "result" => self.turn_result(frame),
            "rate_limit_event" => self.rate_limit(frame),
            "stream_event" => self.stream(frame),
            "control_response" => self.control_response(frame),
            "control_request" => self.inbound_control(frame),
            "control_cancel_request" => self.control_cancel(frame),
            _ => self.unsupported(&frame.env, &frame.env.kind),
        }
    }

    /// The event's own uuid, or the line number.
    fn raw_ref(&self, env: &Envelope) -> String {
        if !env.uuid.is_empty() && safe_id(&env.uuid) {
            env.uuid.clone()
        } else {
            format!("line-{}", self.line)
        }
    }

    fn item(&self, id: String, turn_id: String, raw_ref: String, metadata: Metadata, content: Content) -> Item {
        Item {
            id,
            session_id: self.session.clone(),
            turn_id,
            kind: metadata.kind(),
            raw_ref,
            metadata: Some(metadata),
            content: Some(content),
            ..Item::default()
        }
    }

    /// The item `notice-<raw ref>` of the current turn.
    fn notice(&self, env: &Envelope, level: &str, code: &str, content: NoticeContent) -> Item {
        let raw_ref = self.raw_ref(env);
        let metadata = NoticeMetadata { level: level.to_owned(), code: code.to_owned(), ..NoticeMetadata::default() };
        self.item(format!("notice-{raw_ref}"), self.current_turn(), raw_ref, Metadata::Notice(metadata), Content::Notice(content))
    }

    fn system_notice(&self, env: &Envelope, level: &str, code: &str, text: impl Into<String>) -> Observation {
        records(vec![self.notice(env, level, code, NoticeContent { text: text.into(), ..NoticeContent::default() })])
    }

    /// At most one notice per (type, subtype, label): a repeat revises it with a count.
    fn unsupported(&mut self, env: &Envelope, label: &str) -> Observation {
        let label: String = cut(self.redactor.as_ref(), label, MAX_LABEL_BYTES).chars().filter(|c| !c.is_control()).collect();
        let mut key = format!("{}\0{}\0{label}", prefix(&env.kind, MAX_LABEL_BYTES), prefix(&env.subtype, MAX_LABEL_BYTES));
        let mut label = label;
        if !self.unsupported.contains_key(&key) && self.unsupported.len() >= MAX_UNSUPPORTED_KINDS {
            key = String::new();
            label = "other events".to_owned();
        }
        if let Some((item, count)) = self.unsupported.get_mut(&key) {
            *count += 1;
            let text = format!("{label} \u{d7}{count}");
            return updates(vec![revise(item, |next| next.content = Some(notice_text(text)))]);
        }
        let raw_ref = self.raw_ref(env);
        let turn = self.current_turn();
        let mut item = Item::unsupported_event(&format!("notice-{raw_ref}"), &self.session, &turn, &raw_ref);
        item.content = Some(notice_text(label));
        self.unsupported.insert(key, (item.clone(), 1));
        records(vec![item])
    }

    /// Puts the next revision of a tracked item and returns the pair.
    fn update(&mut self, id: &str, change: impl FnOnce(&mut Item)) -> Option<Update> {
        let mut item = self.items.get(id)?.clone();
        let update = revise(&mut item, change);
        self.items.put(item);
        Some(update)
    }

    /// The sizes of the bounded state: items, subagent runs, links, event tallies, text counters.
    pub fn tracked_counts(&self) -> [usize; 5] {
        let [runs, links, events] = self.subagents.counts();
        [self.items.len(), runs, links, events, self.counters.len()]
    }

    /// The bytes held for later frames: what waits for a turn, ended subagents and control answers; then
    /// the nested calls owned by subagent runs.
    #[cfg(test)]
    pub(crate) fn held(&self) -> [usize; 4] {
        [self.held.bytes(), self.subagents.resumable_bytes(), self.control_answers.bytes(), self.subagents.owned()]
    }

    fn metadata(&self, id: &str) -> Option<&Metadata> {
        self.items.get(id).and_then(|i| i.metadata.as_ref())
    }

    fn is_kind(&self, id: &str, kind: Kind) -> bool {
        self.items.get(id).is_some_and(|i| i.kind == kind)
    }
}

/// Bumps the revision, applies `change` and returns the pair; `item` becomes the new one.
fn revise(item: &mut Item, change: impl FnOnce(&mut Item)) -> Update {
    let before = item.clone();
    item.revision += 1;
    change(item);
    Update { before, after: item.clone() }
}
