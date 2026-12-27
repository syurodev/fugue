//! The bounds of the observer's rules: which item a key names, the budgets of a session, what is
//! written again, and what the queue and a tool's input may hold.

use std::fs;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_storage::db_error;
use fugue_workitems::{LinkInput, LinkSource, LinkState, LinkTargetKind};

use super::observer::{prompt, said, tool, ISSUE, TOOL};
use super::{repository, write, Rig, CONFIG};
use crate::services::transcript::Committed;
use crate::services::workitems::link_rules::{Linker, Said};

const SITE: &str = "acme.atlassian.net";

impl Rig {
    fn linker(&self) -> Linker {
        let core = &self.host.core;
        Linker {
            items: self.host.work_items.items.clone(),
            workspaces: Arc::clone(&core.workspaces),
            transcripts: Arc::clone(&core.transcripts),
            vault: core.vault.clone(),
            logger: Arc::clone(&core.logger),
        }
    }

    async fn jira(&self, site: &str, key: &str) -> String {
        let items = &self.host.work_items.items;
        items.get_or_create_jira_item(&self.workspace, site, key).await.unwrap().0.item_id
    }

    async fn state_of(&self, item: &str, session: &str) -> Option<LinkState> {
        let items = &self.host.work_items.items;
        items.link_state(item, LinkTargetKind::Session, session).await.unwrap()
    }

    async fn snapshot_status(&self, item: &str) -> Option<String> {
        let item = self.host.work_items.items.get_work_item(item).await.unwrap();
        item.snapshot.map(|snapshot| snapshot.status_name)
    }
}

fn keys(numbers: std::ops::Range<u32>) -> String {
    numbers.map(|n| format!("ENG-{n}")).collect::<Vec<_>>().join(" ")
}

#[tokio::test]
async fn a_key_names_no_item_of_a_site_the_workspace_does_not_configure() {
    let rig = Rig::new().await;
    let elsewhere = rig.jira("other.atlassian.net", "ENG-7").await;
    rig.session("s-1").await;
    rig.commit(said("s-1", "a1", "See ENG-7")).await;
    assert_eq!(rig.links_of("s-1").await, 0, "a mention suggests nothing of another site");
    rig.commit(prompt("s-1", "u1", "fix ENG-7")).await;
    assert_eq!((rig.links_of("s-1").await, rig.state_of(&elsewhere, "s-1").await), (1, None));
    let items = &rig.host.work_items.items;
    let here = items.find_jira_by_key("ENG-7").await.unwrap();
    assert!(here.iter().any(|item| item.external_site == SITE), "the item of the configured site is made");
    rig.stop().await;
}

#[tokio::test]
async fn an_address_keeps_its_site_up_to_the_snapshot() {
    let rig = Rig::new().await;
    let two = CONFIG.replace(&format!("sites = [\"{SITE}\"]"), &format!("sites = [\"{SITE}\", \"second.atlassian.net\"]"));
    write(&rig.host.path("home/Fugue/config.toml"), &two);
    let (first, second) = (rig.jira(SITE, "ENG-8").await, rig.jira("second.atlassian.net", "ENG-8").await);
    rig.session("s-1").await;
    let input = r#"{"issueIdOrKey":"https://second.atlassian.net/browse/ENG-8"}"#;
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), input, &ISSUE.replace("ENG-40", "ENG-8"))).await;
    assert_eq!((rig.state_of(&second, "s-1").await, rig.state_of(&first, "s-1").await), (Some(LinkState::Linked), None));
    assert_eq!((rig.snapshot_status(&second).await.as_deref(), rig.snapshot_status(&first).await), (Some("In Progress"), None));
    rig.stop().await;
}

#[tokio::test]
async fn a_tool_input_names_a_key_of_a_known_project_only() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let input = r#"{"issueIdOrKey":"ZZZ-1"}"#;
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), input, &ISSUE.replace("ENG-40", "ZZZ-1"))).await;
    assert!(rig.keyed("ZZZ-1").await.is_none());
    rig.stop().await;
}

#[tokio::test]
async fn suggestions_have_a_budget_of_their_own_and_a_link_past_the_cap_still_gets_snapshots() {
    let rig = Rig::new().await;
    for n in 1..=24 {
        rig.jira(SITE, &format!("ENG-{n}")).await;
    }
    rig.session("s-1").await;
    rig.commit(said("s-1", "a1", &keys(1..13))).await;
    rig.commit(said("s-1", "a2", &keys(13..25))).await;
    assert_eq!(rig.links_of("s-1").await, 16);
    for turn in 0..4_u32 {
        rig.commit(prompt("s-1", &format!("u{turn}"), &keys(100 + turn * 16..116 + turn * 16))).await;
    }
    assert_eq!(rig.links_of("s-1").await, 16 + 64);

    // A link the user makes past every budget is one of the session's all the same.
    let late = rig.jira(SITE, "ENG-40").await;
    let link = LinkInput {
        item_id: late.clone(),
        target_kind: LinkTargetKind::Session,
        target_ref: "s-1".to_owned(),
        source: LinkSource::Manual,
        state: LinkState::Linked,
    };
    rig.host.work_items.items.link_item(link).await.unwrap();
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), r#"{"issueIdOrKey":"ENG-40"}"#, ISSUE)).await;
    assert_eq!(rig.snapshot_status(&late).await.as_deref(), Some("In Progress"));
    // A suggestion is not confirmed once the links are spent.
    rig.commit(prompt("s-1", "u9", "ENG-1")).await;
    let first = rig.keyed("ENG-1").await.unwrap().item_id;
    assert_eq!(rig.state_of(&first, "s-1").await, Some(LinkState::Suggested));
    rig.stop().await;
}

#[tokio::test]
async fn a_repeated_key_takes_one_place_of_a_text() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let text = format!("{}ENG-2", "ENG-1 ".repeat(20));
    rig.commit(prompt("s-1", "u1", &text)).await;
    assert_eq!(rig.links_of("s-1").await, 2);
    rig.stop().await;
}

#[tokio::test]
async fn a_link_that_is_there_is_written_again_only_to_confirm_it() {
    let rig = Rig::new().await;
    let id = rig.jira(SITE, "ENG-1").await;
    rig.session("s-1").await;
    // The time of the link, and whether it is still the one set here.
    let age = || async {
        let item = rig.host.work_items.items.get_work_item(&id).await.unwrap();
        let link = item.links.into_iter().find(|link| link.target_kind == LinkTargetKind::Session).unwrap();
        (link.state, link.last_at == UNIX_EPOCH + Duration::from_millis(1))
    };
    let backdate = || async {
        let old = "UPDATE work_item_links SET last_at = 1";
        rig.host.core.store.call(move |conn| conn.execute(old, []).map_err(|err| db_error("backdate", err))).await.unwrap();
    };
    rig.commit(said("s-1", "a1", "ENG-1")).await;
    backdate().await;
    rig.commit(said("s-1", "a2", "ENG-1")).await;
    assert_eq!(age().await, (LinkState::Suggested, true));
    rig.commit(prompt("s-1", "u1", "ENG-1")).await;
    assert_eq!(age().await, (LinkState::Linked, false));
    backdate().await;
    rig.commit(prompt("s-1", "u2", "ENG-1")).await;
    rig.commit(said("s-1", "a3", "ENG-1")).await;
    assert_eq!(age().await, (LinkState::Linked, true));
    rig.stop().await;
}

#[tokio::test]
async fn what_waits_is_bounded_in_bytes_and_the_room_comes_back() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let observer = rig.host.work_items.observer.clone();
    let big = "x ".repeat(128 * 1024);
    let before = observer.taken();
    // Nothing is awaited between them, so the worker takes none meanwhile.
    for n in 0..40 {
        observer.committed("s-1", &prompt("s-1", &format!("u{n}"), &big));
    }
    assert_eq!(observer.taken() - before, 32);
    rig.settled().await;
    observer.committed("s-1", &prompt("s-1", "u-after", &big));
    assert_eq!(observer.taken() - before, 33);
    rig.settled().await;
    rig.stop().await;
}

#[tokio::test]
async fn a_burst_of_small_items_is_taken_whole() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let observer = rig.host.work_items.observer.clone();
    let before = observer.taken();
    // Nothing is awaited between them, so the worker takes none meanwhile.
    for n in 0..1000 {
        observer.committed("s-1", &prompt("s-1", &format!("u{n}"), "go on"));
    }
    assert_eq!(observer.taken() - before, 1000);
    rig.stop().await;
}

#[tokio::test]
async fn a_tool_input_over_its_cap_names_nothing() {
    let rig = Rig::new().await;
    rig.session("s-1").await;
    let input = format!(r#"{{"issueIdOrKey":"ENG-40","pad":"{}"}}"#, "y".repeat(70 * 1024));
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), &input, ISSUE)).await;
    assert!(rig.keyed("ENG-40").await.is_none());
    rig.stop().await;
}

#[tokio::test]
async fn an_item_that_waited_is_not_linked_once_the_vault_is_locked() {
    let rig = Rig::new().await;
    let id = rig.jira(SITE, "ENG-10").await;
    rig.session("s-1").await;
    rig.host.core.vault.lock();
    rig.linker().session("s-1", Said::Prompt("ENG-10".to_owned())).await;
    assert_eq!(rig.state_of(&id, "s-1").await, None);
    rig.stop().await;
}

#[tokio::test]
async fn a_missing_and_an_invalid_root_are_not_used() {
    let rig = Rig::new().await;
    let (gone, moved, aside) = (rig.host.path("gone"), rig.host.path("moved"), rig.host.path("aside"));
    repository(&gone, false);
    repository(&moved, false);
    rig.add_root("gone", &gone).await;
    rig.add_root("moved", &moved).await;
    let names = || async {
        let facts = rig.linker().facts(&rig.workspace).await.unwrap();
        facts.roots.iter().map(|root| root.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names().await, ["app", "gone", "moved"]);
    fs::remove_dir_all(&gone).unwrap();
    // The path now leads elsewhere.
    fs::rename(&moved, &aside).unwrap();
    symlink(&aside, &moved).unwrap();
    assert_eq!(names().await, ["app"]);
    rig.stop().await;
}
