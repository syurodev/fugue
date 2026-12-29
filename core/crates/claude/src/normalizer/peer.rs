//! `user` frames of another agent (`origin.kind` `peer`): the report a background subagent handed back, or a message
//! it sent. Each is a notice of its own. All of it is the agent's text, which is data: it is never a message of the
//! user, a compaction summary or the echo of a send.

use fugue_transcript::{Content, Item, Metadata, NoticeContent, NOTICE_AGENT_MESSAGE, NOTICE_SUBAGENT_REPORT};
use fugue_vendor_contract::Observation;

use super::{records, Envelope, Normalizer, INFO};
use crate::limits::{MAX_ASKER_DESCRIPTION, MAX_RESUMABLE_RESULT};
use crate::vendor_text::sanitize_within;
use crate::wire::{Obj, Read};

struct Peer {
    handback: bool,
    /// The report of a hand-back, without the CLI's words around it.
    report: String,
    body: String,
    /// The vendor's task id of the sender.
    task: String,
    /// The sender's kind of agent, as the CLI names it.
    name: String,
}

fn read(origin: &Obj<'_>) -> Read<Peer> {
    let (task, from) = (origin.str("senderTaskId")?, origin.str("from")?);
    Ok(Peer {
        handback: origin.bool("handback")?,
        report: origin.str("handbackReportText")?,
        body: origin.str("body")?,
        task: if task.is_empty() { from } else { task },
        name: origin.str("name")?,
    })
}

impl Normalizer {
    /// The subagent item of the run `task`, which may have ended.
    fn run_of(&mut self, task: &str) -> Option<&Item> {
        if task.is_empty() {
            return None;
        }
        if self.items.subagent_of(task).is_some() {
            return self.items.subagent_of(task);
        }
        self.subagents.resumable.get_mut(task).map(|item| &*item)
    }

    pub(super) fn peer_message(&mut self, env: &Envelope, origin: &Obj<'_>) -> Observation {
        let Ok(peer) = read(origin) else { return self.unsupported(env, "user/peer") };
        // The body of a hand-back is the CLI's own words to Claude around the report, never shown.
        let (code, text) = match peer.handback {
            true => (NOTICE_SUBAGENT_REPORT, &peer.report),
            false => (NOTICE_AGENT_MESSAGE, &peer.body),
        };
        let text = sanitize_within(self.redactor.as_ref(), text, MAX_RESUMABLE_RESULT);
        let run = self.run_of(&peer.task).map(|item| {
            let (name, description) = match &item.content {
                Some(Content::Subagent(content)) => (content.name.clone(), content.description.clone()),
                _ => Default::default(),
            };
            (item.id.clone(), name, description)
        });
        let (run, name, description) = run.unwrap_or_else(|| (String::new(), peer.name, String::new()));
        let named: Vec<&str> = [name.trim(), description.trim()].into_iter().filter(|part| !part.is_empty()).collect();
        let sender = sanitize_within(self.redactor.as_ref(), &named.join(" \u{b7} "), MAX_ASKER_DESCRIPTION).replace('\n', " ");
        let mut item = self.notice(env, INFO, code, NoticeContent { text, sender, ..NoticeContent::default() });
        // A frame said twice is one row: the store refuses a second item of an id.
        if self.released.has(&item.id) {
            return Observation::default();
        }
        self.released.add(&item.id);
        if let Some(Metadata::Notice(meta)) = &mut item.metadata {
            meta.run = run;
        }
        records(vec![item])
    }
}
