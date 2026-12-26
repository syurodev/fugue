//! Fetched text and the protected values: masked on every way out, and not sent at all when the
//! vault locks before the masking is done.

use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_transcript::Redactor;
use fugue_vault::Vault;
use fugue_workitems::StepInput;

use super::observer::{tool, ISSUE, TOOL};
use super::{listed, refresh, Rig, WAIT};
use crate::events::DurableTopic;
use crate::services::transcript::Masker;
use crate::services::workitems::topic::Topic;
use crate::services::workitems::{create, roots, rpc, wire};

/// Locks the vault when it is first asked to mask, and then masks nothing: what a lock between
/// the read and the masking does.
struct Locking(Vault);

impl Redactor for Locking {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.0.lock();
        Cow::Borrowed(text)
    }
}

impl Masker for Locking {
    fn generation(&self) -> u64 {
        0
    }
}

const SECRET: &str = "plum-orchard-seven";

/// A host that knows one protected value, with an item whose snapshot holds it everywhere.
async fn with_snapshot() -> (Rig, String) {
    let rig = Rig::new().await;
    let put = secretspb::PutSecretRequest {
        command_id: "p1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "token".to_owned(),
        value: SECRET.as_bytes().to_vec(),
        ..Default::default()
    };
    rig.app.put_secret(put).await.unwrap();
    rig.session("s-1").await;
    let issue = ISSUE.replace("Read me", SECRET).replace("In Progress", SECRET).replace("Sam", SECRET).replace("Sprint 4", SECRET);
    rig.commit(tool("s-1", "r1", (TOOL, "succeeded"), r#"{"issueIdOrKey":"ENG-40"}"#, &issue)).await;
    let id = rig.keyed("ENG-40").await.unwrap().item_id;
    (rig, id)
}

async fn topic_text(rig: &Rig, mask: Arc<dyn Masker>) -> String {
    let topic = Topic(rig.host.work_items.items.clone(), mask, rig.host.core.vault.clone());
    String::from_utf8(topic.snapshot().await.unwrap().0).unwrap()
}

#[tokio::test]
async fn a_snapshot_leaves_the_host_masked_in_every_field() {
    let (rig, id) = with_snapshot().await;
    let stored = rig.keyed("ENG-40").await.unwrap().snapshot.unwrap();
    assert!(stored.title.contains(SECRET) && stored.status_name == SECRET && stored.fields["Sprint"] == SECRET);
    let work = rig.host.work_items.clone();
    let got = rpc::get(work.clone(), pb::GetWorkItemRequest { item_id: id, ..Default::default() }).await.unwrap();
    let kept = got.item.snapshot.as_option().unwrap();
    assert!(!kept.status_name.is_empty() && !kept.assignee.is_empty() && !kept.title.is_empty() && !kept.fields.is_empty());
    let shown = format!("{} {} {} {:?}", kept.title, kept.status_name, kept.assignee, kept.fields);
    assert!(!shown.contains(SECRET), "{shown}");
    let list = rpc::list(work, pb::ListWorkItemsRequest::default()).await.unwrap();
    assert!(!format!("{:?}", list.items[0].snapshot.as_option().unwrap().title).contains(SECRET));
    let topic = topic_text(&rig, rig.host.core.transcripts.mask()).await;
    assert!(topic.contains("ENG-40") && topic.contains("\"title\":") && !topic.contains(SECRET), "{topic}");
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_before_the_masking_is_done_drops_the_fetched_text() {
    let (rig, id) = with_snapshot().await;
    let work = rig.host.work_items.clone();
    let under = rig.host.core.vault.snapshot();
    let item = work.items.get_work_item(&id).await.unwrap();
    let message = work.masked(&under, &Locking(rig.host.core.vault.clone()), |mask| wire::item(&item, mask));
    assert!(message.vault_locked && message.snapshot.as_option().is_none() && message.title.is_empty());

    rig.host.unlock(&rig.app).await;
    let topic = topic_text(&rig, Arc::new(Locking(rig.host.core.vault.clone()))).await;
    assert!(topic.contains("\"vault_locked\":true") && !topic.contains(SECRET) && !topic.contains("\"title\":"), "{topic}");
    rig.stop().await;
}

/// Locks the vault when it is asked to mask one word.
struct LockingAt(Vault, &'static str);

impl Redactor for LockingAt {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if text == self.1 {
            self.0.lock();
        }
        Cow::Borrowed(text)
    }
}

impl Masker for LockingAt {
    fn generation(&self) -> u64 {
        0
    }
}

#[tokio::test]
async fn a_lock_while_a_later_item_of_a_page_is_masked_seals_the_earlier_ones() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let ids = [rig.item(&work, "First").await.item_id, rig.item(&work, "Second").await.item_id];
    let prs = format!("[{},{}]", listed(1, "feat/PAY-1-x", "one"), listed(2, "feat/PAY-2-x", "two"));
    rig.answers("list.json", &prs);
    refresh(&work, &[&ids[0], &ids[1]]).await;
    let under = rig.host.core.vault.snapshot();
    let mut page = work.items.list_work_items_page(Default::default()).await.unwrap().items;
    page.sort_by(|a, b| a.board_key.cmp(&b.board_key));

    // The masking of the second item's request is where the vault locks.
    let shown = rpc::summaries(&work, &under, &LockingAt(rig.host.core.vault.clone(), "two"), &page);
    assert_eq!(shown.len(), 2);
    for item in &shown {
        assert!(item.vault_locked && item.title.is_empty() && item.pull_requests.iter().all(|pr| pr.title.is_empty()), "{item:?}");
        assert_eq!(item.pull_requests.len(), 1);
    }
    work.close(WAIT).await;
    rig.stop().await;
}

/// What happens to the vault under a call.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Locked,
    /// Locked and unlocked again: open, but not the vault the call started under.
    UnlockedAgain,
}

/// Makes the call that `make` gives again and again, each time locking the vault one wait later,
/// until it ends before the lock: `sealed` looks at what a call answered after it. `make` is
/// given the revision of the item `id` at that moment.
async fn lock_at_each_wait<F: Future>(rig: &Rig, id: &str, then: Then, make: impl Fn(u64) -> F, sealed: impl Fn(F::Output)) {
    let mut waits = 1;
    for _ in 0..80 {
        let revision = rig.host.work_items.items.get_work_item(id).await.unwrap().revision;
        let mut call = Box::pin(make(revision));
        let mut ended = false;
        for _ in 0..waits {
            ended = futures::poll!(&mut call).is_ready();
            if ended {
                break;
            }
            // Lets what the call waits for happen.
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if ended {
            // On a loaded machine an answer may be there at the first look: tried again.
            if waits > 1 {
                return;
            }
            continue;
        }
        rig.host.core.vault.lock();
        if then == Then::UnlockedAgain {
            rig.host.unlock(&rig.app).await;
        }
        sealed(call.await);
        rig.host.unlock(&rig.app).await;
        waits += 1;
    }
    panic!("the call did not end, or never waited");
}

fn closed(item: &pb::WorkItem) {
    assert!(item.vault_locked && item.title.is_empty() && item.steps.iter().all(|step| step.content.is_empty()), "{item:?}");
    assert!(item.note.as_option().is_none_or(|note| note.markdown.is_empty()), "{item:?}");
}

#[tokio::test]
async fn an_answer_made_after_a_lock_holds_nothing_sealed() {
    let rig = Rig::new().await;
    let work = rig.host.work_items.clone();
    let create = pb::CreateLocalWorkItemRequest {
        command_id: "c1".to_owned(),
        workspace_id: rig.workspace.clone(),
        title: "Sealed".to_owned(),
        ..Default::default()
    };
    let made = create::create(work.clone(), create.clone()).await.unwrap();
    let id = made.item.item_id.clone();
    let items = &work.items;
    let steps = vec![StepInput { step_id: String::new(), content: "a step".to_owned(), done: false }];
    items.update_steps(&id, 1, steps).await.unwrap();
    items.update_note(&id, 0, "a note".to_owned()).await.unwrap();
    // The masker reads the protected values anew after each unlock, which is a wait of its own.
    let get = |_| rpc::get(work.clone(), pb::GetWorkItemRequest { item_id: id.clone(), ..Default::default() });
    // A read is made again when the vault changes under it, so only the lock is looked at here.
    lock_at_each_wait(&rig, &id, Then::Locked, get, |got| closed(&got.unwrap().item)).await;
    // A change of roots reads its answer after other waits, so only the lock is looked at there.
    let roots = |expected_revision| {
        let request = pb::SetWorkItemRootsRequest { item_id: id.clone(), expected_revision, ..Default::default() };
        roots::set(work.clone(), request)
    };
    // A write refused by the lock is as good: it answers nothing.
    lock_at_each_wait(&rig, &id, Then::Locked, roots, |got| got.iter().for_each(|got| closed(&got.item))).await;
    for then in [Then::Locked, Then::UnlockedAgain] {
        let list = |_| rpc::list(work.clone(), pb::ListWorkItemsRequest::default());
        lock_at_each_wait(&rig, &id, then, list, |got| {
            let got = got.unwrap();
            assert!(got.items.iter().all(|item| item.vault_locked && item.title.is_empty()), "{got:?}");
        })
        .await;
        let replay = |_| create::create(work.clone(), create.clone());
        lock_at_each_wait(&rig, &id, then, replay, |got| closed(&got.unwrap().item)).await;
        let status = |expected_revision| {
            let request = pb::SetLocalStatusRequest {
                item_id: id.clone(),
                expected_revision,
                status_category: pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_DONE.into(),
                ..Default::default()
            };
            rpc::set_status(work.clone(), request)
        };
        lock_at_each_wait(&rig, &id, then, status, |got| got.iter().for_each(|got| closed(&got.item))).await;
    }
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_while_a_request_is_masked_leaves_it_untitled() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "a title")));
    refresh(&work, &[&id]).await;
    let item = work.items.get_work_item(&id).await.unwrap();
    let titles = |mask: &dyn Masker| {
        let under = rig.host.core.vault.snapshot();
        let message = work.masked(&under, mask, |mask| {
            let mut out = wire::item(&item, mask);
            out.pull_requests = work.pull_requests(&id, mask);
            out
        });
        message.pull_requests.into_iter().map(|pr| pr.title).collect::<Vec<_>>()
    };
    assert_eq!(titles(&*rig.host.core.transcripts.mask()), ["a title"]);
    assert_eq!(titles(&Locking(rig.host.core.vault.clone())), [""]);
    work.close(WAIT).await;
    rig.stop().await;
}
