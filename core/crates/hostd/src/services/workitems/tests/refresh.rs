//! `RefreshWorkItems`: who is listed, how often `gh` runs and with what, and what stays when it
//! fails. The cases of `workitems_pr_test.go`.

use std::fs;
use std::process::Command;
use std::time::Duration;

use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::workitems::v1 as pb;

use super::{link_branch, refresh, repository, told, Rig, WAIT};
use crate::services::served::until;
use crate::services::workitems::pr::{Ci, Reader};
use crate::services::workitems::rpc;

const AUTH: &str = "auth status";
const LIST: &str = "pr list --state=all --limit=100";

fn listed(number: u32, head: &str, title: &str, checks: &str) -> String {
    format!(
        r#"{{"number":{number},"title":"{title}","url":"https://github.com/acme/app/pull/{number}","state":"OPEN",
"isDraft":false,"headRefName":"{head}","reviewDecision":"REVIEW_REQUIRED","statusCheckRollup":[{checks}],
"updatedAt":"2026-01-02T0{}:00:00Z"}}"#,
        number % 10
    )
}

const GREEN: &str = r#"{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}"#;

#[tokio::test]
async fn an_item_is_listed_at_most_once_a_minute_and_tells_only_of_a_change() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    let other = listed(2, "chore/x", "nothing here ENG-420 PAY 1", "");
    rig.answers("list.json", &format!("[{},{other}]", listed(1, "feat/PAY-1-x", "start", GREEN)));

    // One id twice is one item.
    assert_eq!(refresh(&work, &[&id, &format!(" {id} ")]).await, vec![id.clone()]);
    let prs = work.prs.of(&id);
    assert_eq!(prs.iter().map(|pr| (pr.number, pr.ci)).collect::<Vec<_>>(), vec![(1, Ci::Success)]);
    assert_eq!((prs[0].repo.as_str(), prs[0].state.as_str(), prs[0].review.as_str()), ("acme/app", "open", "review_required"));
    assert_eq!((rig.calls(), told(&work, &id).await), (vec![AUTH.to_owned(), LIST.to_owned()], 1));

    clock.advance(Duration::from_secs(59));
    assert!(refresh(&work, &[&id]).await.is_empty());
    clock.advance(Duration::from_secs(1));
    assert_eq!(refresh(&work, &[&id]).await, vec![id.clone()]);
    // The sign-in still holds, and nothing changed.
    assert_eq!((rig.calls().len(), told(&work, &id).await), (3, 1));

    clock.advance(Duration::from_secs(5 * 60));
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "renamed", GREEN)));
    refresh(&work, &[&id]).await;
    assert_eq!(rig.calls()[3..], [AUTH.to_owned(), LIST.to_owned()]);
    assert_eq!((work.prs.of(&id)[0].title.as_str(), told(&work, &id).await), ("renamed", 2));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_linked_branch_the_list_lacks_is_asked_for_by_name_and_no_unsafe_one() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    for reference in ["app:feat/other", "app:-evil", "app:a..b", "app:--repo=x/y", "elsewhere:main2"] {
        link_branch(&work, &id, reference).await;
    }
    rig.answers("head-feat_other.json", &format!("[{}]", listed(7, "feat/other", "by branch", "")));

    refresh(&work, &[&id]).await;
    assert_eq!(rig.calls(), [AUTH, LIST, "pr list --state=all --head=feat/other"]);
    assert_eq!(work.prs.of(&id).iter().map(|pr| pr.number).collect::<Vec<_>>(), vec![7]);

    // Ten minutes the branch is not asked again, and a failure after that keeps what it showed.
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(rig.calls()[3..], [LIST.to_owned()]);
    clock.advance(Duration::from_secs(10 * 60));
    rig.answers("head-feat_other.json", "not json");
    refresh(&work, &[&id]).await;
    assert_eq!((work.prs.of(&id).len(), told(&work, &id).await), (1, 1));
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_missing_or_signed_out_gh_is_a_state_and_no_error() {
    let rig = Rig::new().await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start", "")));
    refresh(&work, &[&id]).await;

    rig.answers("logged-out", "");
    clock.advance(Duration::from_secs(5 * 60));
    assert_eq!(refresh(&work, &[&id]).await.len(), 1);
    assert_eq!((work.prs.reader(), work.prs.of(&id).len(), told(&work, &id).await), (Reader::GhLoggedOut, 0, 2));
    clock.advance(Duration::from_secs(61));
    refresh(&work, &[&id]).await;
    assert_eq!(told(&work, &id).await, 2);
    work.close(WAIT).await;

    let nowhere = rig.host.path("empty").to_str().unwrap().to_owned();
    let (without, _) = rig.service(WAIT, &[("PATH", &nowhere)]);
    let out = without.prs.schedule(vec![id.clone()]).unwrap();
    assert_eq!((out.reader, out.scheduled.len(), out.skipped_fresh.len()), (Reader::GhMissing, 0, 0));
    without.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_root_that_cannot_be_read_keeps_what_it_showed_and_one_elsewhere_is_silent() {
    let rig = Rig::new().await;
    let plain = rig.host.path("plain");
    repository(&plain, false);
    rig.add_root("plain", &plain).await;
    let (work, clock) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "start", "")));
    refresh(&work, &[&id]).await;
    assert_eq!(work.prs.of(&id).len(), 1);
    assert!(!rig.host.log().contains("work items:"), "{}", rig.host.log());

    for (name, text) in [("broken", ""), ("list.json", "[{\"secret\":")] {
        rig.answers(name, text);
        clock.advance(Duration::from_secs(61));
        refresh(&work, &[&id]).await;
        assert_eq!((work.prs.of(&id).len(), told(&work, &id).await), (1, 1));
        if name == "broken" {
            rig.forget(name);
        }
    }
    let log = rig.host.log();
    assert!(log.contains("work items: gh failed: unavailable"), "{log}");
    assert!(log.contains("work items: gh printed something else than asked: unavailable"), "{log}");
    assert!(!log.contains("ghp_leaked_in_stderr") && !log.contains("secret"), "{log}");
    work.close(WAIT).await;
    rig.stop().await;
}

/// Whether the process the fake `gh` started is still there. Signal 0 only asks.
fn running(pid: &str) -> bool {
    Command::new("/bin/kill").args(["-0", pid]).output().unwrap().status.success()
}

async fn child(rig: &Rig) -> String {
    let at = rig.repo.join(".fake-gh/child");
    let read = || fs::read_to_string(&at).unwrap_or_default();
    until("the fake gh started a child", || read().ends_with('\n')).await;
    read().trim().to_owned()
}

#[tokio::test]
async fn a_gh_that_hangs_is_stopped_with_its_children_by_its_time_limit_and_by_a_close() {
    let rig = Rig::new().await;
    rig.answers("hang", "");
    // Long enough for the script to start on a loaded machine.
    let (work, _) = rig.service(Duration::from_secs(1), &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    let first = child(&rig).await;
    until("the child outlived the time limit", || !running(&first)).await;
    assert!(rig.host.log().contains("work items: gh timed out: deadline_exceeded"), "{}", rig.host.log());
    // Not asked again at once.
    assert!(refresh(&work, &[&id]).await.is_empty());
    work.close(WAIT).await;

    fs::remove_file(rig.repo.join(".fake-gh/child")).unwrap();
    let (work, _) = rig.service(Duration::from_secs(600), &[]);
    assert_eq!(work.prs.schedule(vec![id.clone()]).unwrap().scheduled.len(), 1);
    // A second ask while it runs does nothing.
    assert_eq!(work.prs.schedule(vec![id.clone()]).unwrap().skipped_fresh.len(), 1);
    let second = child(&rig).await;
    work.close(WAIT).await;
    until("the child outlived the close", || !running(&second)).await;
    assert!(work.prs.schedule(vec![id]).unwrap().scheduled.is_empty());
    rig.stop().await;
}

#[tokio::test]
async fn gh_gets_the_allowlist_and_nothing_else() {
    let rig = Rig::new().await;
    let given = [("GH_TOKEN", "made-up-token"), ("FUGUE_SESSION_TOKEN", "fugue-secret"), ("SSH_AUTH_SOCK", "/tmp/agent")];
    let (work, _) = rig.service(WAIT, &given);
    let id = rig.item(&work, "Rework").await.item_id;
    refresh(&work, &[&id]).await;
    let env = fs::read_to_string(rig.repo.join(".fake-gh/env")).unwrap();
    let names: Vec<&str> = env.lines().filter_map(|line| line.split_once('=').map(|(name, _)| name)).collect();
    assert!(env.contains("GH_TOKEN=made-up-token\n") && env.contains("GH_PROMPT_DISABLED=1\n") && env.contains("NO_COLOR=1\n"));
    assert!(env.contains("GH_PAGER=cat\n") && env.contains("TERM=dumb\n"));
    assert!(!env.contains("fugue-secret") && !names.contains(&"SSH_AUTH_SOCK"), "{names:?}");
    work.close(WAIT).await;
    rig.stop().await;
}

#[tokio::test]
async fn a_request_is_refused_that_names_too_many_or_no_item() {
    let rig = Rig::new().await;
    let work = &rig.host.work_items;
    let ask = |item_ids: Vec<String>| rpc::refresh(work.clone(), pb::RefreshWorkItemsRequest { item_ids, ..Default::default() });
    for (ids, message) in [
        ((0..201).map(|i| format!("i{i}")).collect(), "at most 200 item_ids may be refreshed at once"),
        (vec!["a".to_owned(), "  ".to_owned()], "item_id must not be empty"),
        (vec!["x".repeat(257)], "item_id is too long"),
    ] {
        let refused = ask(ids).await.unwrap_err();
        assert!(format!("{refused:?}").contains(message), "{refused:?}");
    }
    // Two hundred unknown ids are taken and give nothing.
    let answer = ask((0..200).map(|i| format!("i{i}")).collect()).await.unwrap();
    assert_eq!(answer.scheduled.len(), 200);
    until("the refresh", || work.prs.idle()).await;
    assert!(rig.calls().is_empty());
    rig.stop().await;
}

#[tokio::test]
async fn an_answer_shows_a_request_cleaned_masked_and_untitled_while_locked() {
    let rig = Rig::new().await;
    let secret = "plum-orchard-seven";
    let put = secretspb::PutSecretRequest {
        command_id: "p1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "token".to_owned(),
        value: secret.as_bytes().to_vec(),
        ..Default::default()
    };
    rig.app.put_secret(put).await.unwrap();
    let work = rig.host.work_items.clone();
    let id = rig.item(&work, "Rework").await.item_id;
    let named_after_it = listed(3, "feat/PAY-1-z", "z", "").replace("acme/app", &format!("acme/{secret}"));
    let titled = listed(1, "feat/PAY-1-x", &format!("PAY-1 \u{202e}rm {secret}"), "");
    rig.answers("list.json", &format!("[{titled},{named_after_it}]"));
    refresh(&work, &[&id]).await;

    let get = || rpc::get(work.clone(), pb::GetWorkItemRequest { item_id: id.clone(), ..Default::default() });
    let answer = get().await.unwrap();
    assert_eq!(answer.pr_reader_state, pb::WorkItemPRReaderState::WORK_ITEM_PR_READER_STATE_OK);
    let shown = &answer.item.pull_requests;
    // A repository named after a protected value cannot be masked and stay an address.
    assert_eq!(shown.len(), 1);
    assert!(shown[0].title.starts_with("PAY-1 rm ") && !shown[0].title.contains(secret), "{}", shown[0].title);
    let list = rpc::list(work.clone(), pb::ListWorkItemsRequest::default()).await.unwrap();
    assert_eq!(list.items[0].pull_requests[0].title, shown[0].title);

    rig.host.core.vault.lock();
    let locked = get().await.unwrap();
    // Locked, the mask holds no value to tell the second address by; no title is shown.
    assert!(locked.item.pull_requests.iter().all(|pr| pr.title.is_empty()) && !locked.item.pull_requests.is_empty());
    rig.stop().await;
}
