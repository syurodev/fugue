//! hook_started and hook_response become one notice(hook). Its output is vendor data that travels
//! only in the protected content.

use fugue_transcript::{Content, Item, Metadata, NoticeContent, NoticeMetadata, Redactor, HOOK_OUTCOME_UNKNOWN, NOTICE_HOOK};
use fugue_vendor_contract::Observation;

use super::{records, Frame, Normalizer, INFO};
use crate::limits::{safe_id, MAX_HOOKS, MAX_HOOK_OUTPUT, MAX_ID_BYTES, MAX_PENDING_HOOK_BYTES};
use crate::redact::cut;
use crate::wire::{Obj, Read};

pub(super) struct HookRun {
    name: String,
    event: String,
    raw_ref: String,
    turn: String,
    /// Orders unanswered hooks by when they started.
    line: u64,
}

struct Hook {
    id: String,
    name: String,
    event: String,
    output: String,
    exit_code: Option<i64>,
    outcome: String,
}

fn read(body: &Obj<'_>) -> Read<Hook> {
    let (stdout, stderr) = (body.str("stdout")?, body.str("stderr")?);
    let mut output = body.str("output")?;
    if output.is_empty() {
        output = match (stdout.is_empty(), stderr.is_empty()) {
            (false, false) => format!("{stdout}\n{stderr}"),
            _ => stdout + &stderr,
        };
    }
    Ok(Hook {
        id: body.str("hook_id")?,
        name: body.str("hook_name")?,
        event: body.str("hook_event")?,
        output,
        exit_code: body.opt_int("exit_code")?,
        outcome: body.str("outcome")?,
    })
}

fn bounded(redactor: &dyn Redactor, mut hook: Hook) -> Hook {
    for field in [&mut hook.name, &mut hook.event, &mut hook.outcome] {
        *field = cut(redactor, field, MAX_ID_BYTES);
    }
    hook.output = cut(redactor, &hook.output, MAX_HOOK_OUTPUT);
    hook
}

fn held_bytes(item: &Item) -> usize {
    match &item.content {
        Some(Content::Notice(c)) => c.text.len() + c.hook.len() + c.event.len() + c.outcome.len(),
        _ => 0,
    }
}

fn first(a: String, b: &str) -> String {
    if a.is_empty() {
        b.to_owned()
    } else {
        a
    }
}

impl Normalizer {
    fn hook_item(&self, turn: String, raw_ref: String, id: &str, content: NoticeContent) -> Item {
        // A non-zero exit or a failed outcome is an error; an unfinished hook is not a known failure.
        let failed =
            content.exit_code.is_some_and(|c| c != 0) || matches!(content.outcome.as_str(), "error" | "failed" | "failure" | "timeout");
        let metadata = NoticeMetadata {
            level: if failed { "error" } else { INFO }.to_owned(),
            code: NOTICE_HOOK.to_owned(),
            ..NoticeMetadata::default()
        };
        self.item(format!("hook-{id}"), turn, raw_ref, Metadata::Notice(metadata), Content::Notice(content))
    }

    pub(super) fn hook_started(&mut self, frame: &Frame<'_>) -> Observation {
        let label = "system/hook_started";
        let hook = match read(&frame.body) {
            Ok(hook) if !hook.id.is_empty() && safe_id(&hook.id) => bounded(self.redactor.as_ref(), hook),
            _ => return self.unsupported(&frame.env, label),
        };
        if self.hooks.len() >= MAX_HOOKS && !self.hooks.contains_key(&hook.id) {
            return self.unsupported(&frame.env, label);
        }
        let run =
            HookRun { name: hook.name, event: hook.event, raw_ref: self.raw_ref(&frame.env), turn: self.current_turn(), line: self.line };
        self.hooks.insert(hook.id, run);
        Observation::default()
    }

    /// A finished hook goes on its turn, or waits for the first one: a startup hook runs before the
    /// first send.
    pub(super) fn hook_response(&mut self, frame: &Frame<'_>) -> Observation {
        let hook = match read(&frame.body) {
            Ok(hook) if !hook.id.is_empty() && safe_id(&hook.id) => bounded(self.redactor.as_ref(), hook),
            _ => return self.unsupported(&frame.env, "system/hook_response"),
        };
        let (mut name, mut event, mut turn) = (hook.name, hook.event, self.current_turn());
        if let Some(run) = self.hooks.remove(&hook.id) {
            name = first(name, &run.name);
            event = first(event, &run.event);
            turn = first(run.turn, &turn);
        }
        let content =
            NoticeContent { text: hook.output, hook: name, event, outcome: hook.outcome, exit_code: hook.exit_code, link: String::new() };
        let item = self.hook_item(turn, self.raw_ref(&frame.env), &hook.id, content);
        if item.turn_id.is_empty() {
            self.pending_hooks.push(item);
            while self.pending_hooks.len() > MAX_HOOKS || self.pending_hook_bytes() > MAX_PENDING_HOOK_BYTES {
                self.pending_hooks.remove(0);
            }
            return Observation::default();
        }
        records(vec![item])
    }

    pub(super) fn pending_hook_bytes(&self) -> usize {
        self.pending_hooks.iter().map(held_bytes).sum()
    }

    pub(super) fn attach_pending_hooks(&mut self, observation: &mut Observation) {
        let turn = self.current_turn();
        if self.pending_hooks.is_empty() || turn.is_empty() {
            return;
        }
        let mut held = std::mem::take(&mut self.pending_hooks);
        for item in &mut held {
            item.turn_id.clone_from(&turn);
        }
        held.append(&mut observation.records);
        observation.records = held;
    }

    /// Every hook that started and never answered becomes an item with outcome `unknown`.
    pub(super) fn abandoned_hooks(&mut self) -> Vec<Item> {
        let current = self.current_turn();
        let mut open: Vec<(String, HookRun)> = self.hooks.drain().collect();
        open.sort_by_key(|(_, run)| run.line);
        let mut items = Vec::new();
        for (id, run) in open {
            let turn = first(run.turn.clone(), &current);
            if turn.is_empty() {
                self.hooks.insert(id, run);
                continue;
            }
            let content =
                NoticeContent { hook: run.name, event: run.event, outcome: HOOK_OUTCOME_UNKNOWN.to_owned(), ..NoticeContent::default() };
            items.push(self.hook_item(turn, run.raw_ref, &id, content));
        }
        items
    }
}
