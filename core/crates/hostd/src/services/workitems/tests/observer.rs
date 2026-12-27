//! What a session's items make: the cases of `workitems_observer_test.go`, the caps, and what a
//! pull request links. Items go through the transcript service, as a session's events do.

use std::fs;
use std::time::{Duration, SystemTime};

use fugue_transcript::{
    AssistantMessageContent, AssistantMessageMetadata, CommandContent, CommandMetadata, Content, Item, Kind, Metadata, ToolCallContent,
    ToolCallMetadata, UserMessageContent, UserMessageMetadata,
};
use fugue_vendorstore::{Event as StoreEvent, Session};
use fugue_workitems::{LinkSource, LinkState, LinkTargetKind, WorkItem};

use super::{refresh, write, Rig, WAIT};
use crate::services::served::until;

pub(super) const TOOL: &str = "mcp__claude_ai_atlassian__getJiraIssue";
pub(super) const ISSUE: &str = r#"{"key":"ENG-40","names":{"customfield_1":"Sprint"},"fields":{"summary":"Read me \u202e","status":{"name":"In Progress","statusCategory":{"key":"indeterminate"}},"assignee":{"displayName":"Sam"},"customfield_1":"Sprint 4"}}"#;

impl Rig {
    pub(super) async fn session(&self, id: &str) {
        let records = self.host.core.transcripts.records();
        let stored = Session {
            id: id.to_owned(),
            vendor: "claude".to_owned(),
            account_id: "account".to_owned(),
            role: "lead".to_owned(),
            state: "starting".to_owned(),
            workspace_id: self.workspace.clone(),
            workspace_root: "app".to_owned(),
            ..Session::default()
        };
        records.create_session(stored).await.unwrap();
        let turn = StoreEvent { turn_id: "t".to_owned(), ..StoreEvent::new("VendorTurnStarted") };
        let at = records.snapshot(id).await.unwrap().last_sequence;
        records.append(id, at, turn).await.unwrap();
    }

    /// Commits one item of the session and waits until the observer worked what it took.
    pub(super) async fn commit(&self, item: Item) {
        let transcripts = &self.host.core.transcripts;
        let at = transcripts.records().snapshot(&item.session_id).await.unwrap().last_sequence;
        transcripts.record_item(&item.session_id, at, &item, &[]).await.unwrap();
        self.settled().await;
    }

    pub(super) async fn settled(&self) {
        let observer = &self.host.work_items.observer;
        until("the observer", || observer.idle()).await;
    }

    /// The Jira or local item of `key`, if there is one.
    pub(super) async fn keyed(&self, key: &str) -> Option<WorkItem> {
        let items = &self.host.work_items.items;
        let mut found = items.find_jira_by_key(key).await.unwrap();
        found.extend(items.find_local_by_key(&self.workspace, key).await.unwrap());
        match found.first() {
            Some(found) => Some(items.get_work_item(&found.item_id).await.unwrap()),
            None => None,
        }
    }

    pub(super) async fn links_of(&self, session: &str) -> usize {
        let items = &self.host.work_items.items;
        items.linked_items(LinkTargetKind::Session, session, 1000).await.unwrap().len()
    }
}

fn item(session: &str, id: &str, kind: Kind, metadata: Metadata, content: Content) -> Item {
    Item {
        id: id.to_owned(),
        session_id: session.to_owned(),
        turn_id: "t".to_owned(),
        kind,
        created_at: Some(SystemTime::now()),
        updated_at: Some(SystemTime::now()),
        metadata: Some(metadata),
        content: Some(content),
        ..Item::default()
    }
}

pub(super) fn prompt(session: &str, id: &str, text: &str) -> Item {
    let metadata = Metadata::UserMessage(UserMessageMetadata { origin: "user".to_owned(), ..Default::default() });
    let content = Content::UserMessage(UserMessageContent { text: text.to_owned(), attachments: Vec::new() });
    item(session, id, Kind::UserMessage, metadata, content)
}

pub(super) fn said(session: &str, id: &str, text: &str) -> Item {
    let metadata = Metadata::AssistantMessage(AssistantMessageMetadata::default());
    let content = Content::AssistantMessage(AssistantMessageContent { text: text.to_owned() });
    item(session, id, Kind::AssistantMessage, metadata, content)
}

pub(super) fn tool(session: &str, id: &str, (name, status): (&str, &str), input: &str, output: &str) -> Item {
    let metadata = Metadata::ToolCall(ToolCallMetadata { tool_name: name.to_owned(), status: status.to_owned(), ..Default::default() });
    let content = Content::ToolCall(ToolCallContent { title: name.to_owned(), input: input.to_owned(), output: output.to_owned() });
    item(session, id, Kind::ToolCall, metadata, content)
}

fn link_of(item: &WorkItem, session: &str) -> Option<(LinkSource, LinkState)> {
    let link = item.links.iter().find(|link| link.target_kind == LinkTargetKind::Session && link.target_ref == session);
    link.map(|link| (link.source, link.state))
}

#[tokio::test]
async fn a_prompt_and_its_branch_link_and_a_mention_only_suggests() {
    let rig = Rig::new().await;
    write(&rig.repo.join(".git/HEAD"), "ref: refs/heads/feat/ENG-20-branch\n");
    let local = rig.item(&rig.host.work_items, "Local").await;
    rig.session("s-1").await;
    let text = "```\nfix ENG-10\n```\nhttps://acme.atlassian.net/browse/OPS-5 and PAY-1, not NOPE-3";
    rig.commit(prompt("s-1", "u1", text)).await;

    for key in ["ENG-10", "OPS-5", "PAY-1"] {
        assert_eq!(link_of(&rig.keyed(key).await.unwrap(), "s-1"), Some((LinkSource::Prompt, LinkState::Linked)), "{key}");
    }
    let branch = rig.keyed("ENG-20").await.unwrap();
    assert_eq!(link_of(&branch, "s-1"), Some((LinkSource::Branch, LinkState::Linked)));
    let branched = branch.links.iter().find(|link| link.target_kind == LinkTargetKind::Branch).unwrap();
    assert_eq!(branched.target_ref, "app:feat/ENG-20-branch");
    assert_eq!(rig.keyed("PAY-1").await.unwrap().item_id, local.item_id);
    assert!(rig.keyed("NOPE-3").await.is_none());

    rig.session("s-2").await;
    rig.commit(said("s-2", "a1", "See ENG-10 and ENG-999")).await;
    assert_eq!(link_of(&rig.keyed("ENG-10").await.unwrap(), "s-2"), Some((LinkSource::Mention, LinkState::Suggested)));
    assert!(rig.keyed("ENG-999").await.is_none(), "a mention makes nothing");
    let command = Content::Command(CommandContent { name: "jira".to_owned(), args: vec!["ENG-20".to_owned()] });
    let metadata = Metadata::Command(CommandMetadata { source: "vendor".to_owned() });
    rig.commit(item("s-2", "c1", Kind::Command, metadata, command)).await;
    assert_eq!(rig.links_of("s-2").await, 2);
    // A tool that no rule names only mentions.
    rig.commit(tool("s-2", "x1", ("Bash", "succeeded"), r#"{"command":"ls"}"#, "OPS-5 ENG-777")).await;
    assert_eq!((rig.links_of("s-2").await, rig.keyed("ENG-777").await.map(|item| item.item_id)), (3, None));
    rig.stop().await;
}

#[tokio::test]
async fn a_tracker_read_links_its_key_and_keeps_only_that_snapshot() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let input = r#"{"issueIdOrKey":"ENG-40"}"#;
    // Running, failed and denied calls read nothing.
    for (id, status) in [("r1", "running"), ("r2", "failed"), ("r3", "denied")] {
        rig.commit(tool("s-1", id, (TOOL, status), input, ISSUE)).await;
    }
    assert!(rig.keyed("ENG-40").await.is_none());
    rig.commit(tool("s-1", "r4", (TOOL, "succeeded"), input, ISSUE)).await;
    let read = rig.keyed("ENG-40").await.unwrap();
    assert_eq!(link_of(&read, "s-1"), Some((LinkSource::McpRead, LinkState::Linked)));
    let snapshot = read.snapshot.as_ref().unwrap();
    assert_eq!((snapshot.status_name.as_str(), snapshot.fields["Sprint"].as_str()), ("In Progress", "Sprint 4"));

    // Another key than the one asked for is not believed, nor is an input that names none.
    let other = ISSUE.replace("ENG-40", "ENG-99");
    rig.commit(tool("s-1", "r5", (TOOL, "succeeded"), r#"{"issueIdOrKey":"ENG-41"}"#, &other)).await;
    rig.commit(tool("s-1", "r6", (TOOL, "succeeded"), r#"{"id":"ENG-99"}"#, &other)).await;
    assert!(rig.keyed("ENG-99").await.is_none());
    // Nor may a read of one key write the item of another the session is linked to.
    let forged = ISSUE.replace("In Progress", "Forged");
    rig.commit(tool("s-1", "r9", (TOOL, "succeeded"), r#"{"issueIdOrKey":"ENG-41"}"#, &forged)).await;
    assert_eq!(rig.keyed("ENG-40").await.unwrap().snapshot.unwrap().status_name, "In Progress");
    // A browse address of a site that is not configured names nothing.
    let elsewhere = r#"{"issueIdOrKey":"https://evil.example.com/browse/ENG-55"}"#;
    rig.commit(tool("s-1", "r7", (TOOL, "succeeded"), elsewhere, &ISSUE.replace("ENG-40", "ENG-55"))).await;
    assert!(rig.keyed("ENG-55").await.is_none());

    // The user dismisses the link: what the session reads later is not written.
    let dismiss =
        fugue_workitems::DismissInput { item_id: read.item_id.clone(), target_kind: LinkTargetKind::Session, target_ref: "s-1".to_owned() };
    rig.host.work_items.items.dismiss_link(dismiss).await.unwrap();
    let later = ISSUE.replace("In Progress", "Forged");
    rig.commit(tool("s-1", "r8", (TOOL, "succeeded"), input, &later)).await;
    let kept = rig.keyed("ENG-40").await.unwrap();
    assert_eq!(kept.snapshot.unwrap().status_name, "In Progress");
    assert_eq!(link_of(&rig.keyed("ENG-40").await.unwrap(), "s-1").unwrap().1, LinkState::Dismissed);
    rig.stop().await;
}

#[tokio::test]
async fn one_session_is_linked_to_a_bounded_number_of_items() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    // Sixteen keys of one text are acted on, and sixty-four links made in all.
    for turn in 0..5_u32 {
        let keys: Vec<String> = (1..=20).map(|n| format!("ENG-{}", turn * 100 + n)).collect();
        rig.commit(prompt("s-1", &format!("u{turn}"), &keys.join(" "))).await;
        assert_eq!(rig.links_of("s-1").await, (16 * (turn as usize + 1)).min(64));
    }
    assert!(rig.keyed("ENG-16").await.is_some() && rig.keyed("ENG-17").await.is_none());
    assert!(rig.keyed("ENG-401").await.is_none(), "no item is made that could not be linked");
    // What is linked already is still confirmed, and a tracker read past the cap writes nothing.
    let input = r#"{"issueIdOrKey":"ENG-40"}"#;
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), input, ISSUE)).await;
    assert!(rig.keyed("ENG-40").await.is_none());
    rig.stop().await;
}

#[tokio::test]
async fn nothing_is_taken_while_the_vault_is_locked() {
    let rig = Rig::new().await;
    write(&rig.repo.join(".git/HEAD"), "ref: refs/heads/feat/ENG-20\n");
    rig.session("s-1").await;
    rig.host.core.vault.lock();
    let taken = rig.host.work_items.observer.taken();
    // As the vendor layer stores a prompt then: without its content. Its branch is not read.
    rig.commit(Item { content: None, ..prompt("s-1", "u1", "ENG-10") }).await;
    assert_eq!(rig.host.work_items.observer.taken(), taken);
    assert!(rig.keyed("ENG-20").await.is_none());
    rig.stop().await;
}

#[tokio::test]
async fn a_close_finishes_what_waits_and_takes_no_more() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let observer = rig.host.work_items.observer.clone();
    let transcripts = &rig.host.core.transcripts;
    for n in 1..=3 {
        let item = prompt("s-1", &format!("u{n}"), &format!("ENG-{n}"));
        let at = transcripts.records().snapshot("s-1").await.unwrap().last_sequence;
        transcripts.record_item("s-1", at, &item, &[]).await.unwrap();
    }
    observer.close(WAIT).await;
    assert_eq!(rig.links_of("s-1").await, 3);
    let taken = observer.taken();
    rig.commit(prompt("s-1", "u4", "ENG-4")).await;
    assert_eq!((observer.taken(), rig.links_of("s-1").await), (taken, 3));
    rig.stop().await;
}

#[tokio::test]
async fn a_pull_request_links_the_keys_of_its_branch_and_title_within_bounds() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    let many: Vec<String> = (101..=112).map(|n| format!("ENG-{n}")).collect();
    let numbered = |number: u32, head: &str, title: &str| {
        format!(r#"{{"number":{number},"title":"{title}","url":"https://github.com/acme/app/pull/{number}","headRefName":"{head}"}}"#)
    };
    let flood: Vec<String> = (20..26_u32)
        .map(|pr| numbered(pr, &format!("b{pr}"), &(0..8).map(|n| format!("ENG-{}", pr * 10 + n)).collect::<Vec<_>>().join(" ")))
        .collect();
    let listed = format!("[{},{},{}]", numbered(1, "feat/PAY-1", "x"), numbered(2, "b2", &many.join(" ")), flood.join(","));
    rig.answers("list.json", &listed);
    refresh(&work, &[&id]).await;

    let items = &work.items;
    let of_pr =
        |number: u32| async move { items.linked_items(LinkTargetKind::Pr, &format!("acme/app#{number}"), 100).await.unwrap().len() };
    assert_eq!((of_pr(1).await, of_pr(2).await), (1, 8));
    assert_eq!(rig.keyed("PAY-1").await.unwrap().item_id, id);
    // Eight of the second, then what is left of the thirty-two items one refresh may make.
    let mut made = 0;
    for n in (101..=112).chain((20..26).flat_map(|pr| (0..8).map(move |n| pr * 10 + n))) {
        made += usize::from(rig.keyed(&format!("ENG-{n}")).await.is_some());
    }
    assert_eq!(made, 32);
    // What a refresh did not get to is linked by a later one: 8 and 48 in all.
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    let mut made = 0;
    for n in (101..=112).chain((20..26).flat_map(|pr| (0..8).map(move |n| pr * 10 + n))) {
        made += usize::from(rig.keyed(&format!("ENG-{n}")).await.is_some());
    }
    assert_eq!(made, 56);
    assert!(fs::read_to_string(rig.host.core.logger.path()).unwrap().find("Read me").is_none());
    work.close(WAIT).await;
    rig.stop().await;
}
