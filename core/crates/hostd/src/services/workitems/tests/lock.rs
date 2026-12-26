//! Fetched text and the protected values: masked on every way out, and not sent at all when the
//! vault locks before the masking is done.

use std::borrow::Cow;
use std::sync::Arc;

use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_transcript::Redactor;
use fugue_vault::Vault;

use super::observer::{tool, ISSUE, TOOL};
use super::{listed, refresh, Rig, WAIT};
use crate::events::DurableTopic;
use crate::services::transcript::Masker;
use crate::services::workitems::topic::Topic;
use crate::services::workitems::{rpc, wire};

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
    let item = work.items.get_work_item(&id).await.unwrap();
    let message = work.masked(&Locking(rig.host.core.vault.clone()), |mask| wire::item(&item, mask));
    let kept = message.snapshot.as_option().unwrap();
    assert_eq!((kept.title.as_str(), kept.status_name.as_str(), kept.assignee.as_str(), kept.fields.len()), ("", "", "", 0));

    rig.host.unlock(&rig.app).await;
    let topic = topic_text(&rig, Arc::new(Locking(rig.host.core.vault.clone()))).await;
    assert!(topic.contains("\"vault_locked\":true") && !topic.contains(SECRET) && !topic.contains("\"title\":"), "{topic}");
    rig.stop().await;
}

#[tokio::test]
async fn a_lock_while_a_request_is_masked_leaves_it_untitled() {
    let rig = Rig::new().await;
    let (work, _) = rig.service(WAIT, &[]);
    let id = rig.item(&work, "Rework").await.item_id;
    rig.answers("list.json", &format!("[{}]", listed(1, "feat/PAY-1-x", "a title")));
    refresh(&work, &[&id]).await;
    let titles = |mask: &dyn Masker| work.pull_requests(&id, false, mask).into_iter().map(|pr| pr.title).collect::<Vec<_>>();
    assert_eq!(titles(&*rig.host.core.transcripts.mask()), ["a title"]);
    assert_eq!(titles(&Locking(rig.host.core.vault.clone())), [""]);
    work.close(WAIT).await;
    rig.stop().await;
}
