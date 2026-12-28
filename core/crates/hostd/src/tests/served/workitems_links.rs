//! Links, roots and the plans of linked sessions.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::secrets::v1 as secretspb;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_proto::generated::fugue::workitems::v1::link_work_item_request::ItemRef;
use fugue_proto::generated::fugue::workspace::v1 as workspacepb;
use fugue_vendorstore::{Event as StoreEvent, Item, ItemMetadata, Session};

use super::workitems_rpc::{item, read, said, started};
use super::{Client, DEADLINE};

const SESSION: pb::WorkItemLinkTargetKind = pb::WorkItemLinkTargetKind::WORK_ITEM_LINK_TARGET_KIND_SESSION;

fn link(item_ref: ItemRef, workspace: &str, target: &str) -> pb::LinkWorkItemRequest {
    pb::LinkWorkItemRequest {
        workspace_id: workspace.to_owned(),
        item_ref: Some(item_ref),
        target_kind: SESSION.into(),
        target_ref: target.to_owned(),
        ..Default::default()
    }
}

async fn workspace_of(app: &Client, id: &str) -> workspacepb::Workspace {
    let request = workspacepb::GetWorkspaceRequest { id: id.to_owned(), ..Default::default() };
    let procedure = "/fugue.workspace.v1.WorkspaceService/GetWorkspace";
    let got: workspacepb::GetWorkspaceResponse = app.0.unary(procedure, request, Some(DEADLINE)).await.unwrap();
    got.workspace.as_option().unwrap().clone()
}

/// Names one Jira site and project in the host's configuration.
fn configure_jira(host: &super::Host) {
    let config = "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"ACME\"]\n";
    let mut file = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(host.path("home/Fugue/config.toml")).unwrap();
    file.write_all(config.as_bytes()).unwrap();
}

#[tokio::test]
async fn an_item_is_named_by_its_id_a_key_or_a_browse_url() {
    let (host, app, workspace) = started().await;
    let local = item(&app, &workspace, "c1", "Local").await;
    let linked = app.link_item(link(ItemRef::ItemId(local.item_id.clone()), "", "s-1")).await.unwrap();
    let linked = linked.link.as_option().unwrap();
    assert_eq!((linked.item_id.as_str(), linked.target_ref.as_str()), (local.item_id.as_str(), "s-1"));
    assert_eq!(linked.state, pb::WorkItemLinkState::WORK_ITEM_LINK_STATE_LINKED);
    assert_eq!(linked.source, pb::WorkItemLinkSource::WORK_ITEM_LINK_SOURCE_MANUAL);
    let by_key = app.link_item(link(ItemRef::Key(" PR-1 ".to_owned()), &workspace, "s-2")).await.unwrap();
    assert_eq!(by_key.link.item_id, local.item_id);

    let url = "https://acme.atlassian.net/browse/ACME-7".to_owned();
    let unconfigured = said(app.link_item(link(ItemRef::Url(url.clone()), &workspace, "s-3")).await);
    assert_eq!(unconfigured, ("invalid_argument", "Jira site acme.atlassian.net is not configured".to_owned()));
    configure_jira(&host);
    let by_url = app.link_item(link(ItemRef::Url(url), &workspace, "s-3")).await.unwrap();
    let jira = read(&app, &by_url.link.item_id).await;
    assert_eq!((jira.key.as_str(), jira.external_site.as_str()), ("ACME-7", "acme.atlassian.net"));
    let found = app.link_item(link(ItemRef::Key("ACME-7".to_owned()), "", "s-4")).await.unwrap();
    assert_eq!(found.link.item_id, jira.item_id);
    let made = app.link_item(link(ItemRef::Key("ACME-8".to_owned()), &workspace, "s-4")).await.unwrap();
    assert_eq!(read(&app, &made.link.item_id).await.external_site, "acme.atlassian.net");

    for (request, message) in [
        (link(ItemRef::Url("https://acme.atlassian.net/x".to_owned()), &workspace, "s"), "invalid Jira browse URL"),
        (
            link(ItemRef::Url("https://acme.atlassian.net/browse/ACME-1".to_owned()), "", "s"),
            "workspace_id is required when linking by URL",
        ),
        (link(ItemRef::Key("NOPE-1".to_owned()), &workspace, "s"), "unknown Jira project; provide the browse URL or configure the project"),
        (link(ItemRef::Key("ACME-9".to_owned()), "", "s"), "workspace_id is required when creating a Jira work item by key"),
        (link(ItemRef::ItemId(String::new()), &workspace, "s"), "one of item_id, key, or url is required"),
    ] {
        assert_eq!(said(app.link_item(request).await).1, message);
    }
    let unknown = link(ItemRef::ItemId("nothing".to_owned()), &workspace, "s");
    assert_eq!(said(app.link_item(unknown).await), ("not_found", "get work item".to_owned()));
    let no_kind = pb::LinkWorkItemRequest { target_kind: Default::default(), ..link(ItemRef::Key("PR-1".to_owned()), "", "s") };
    assert_eq!(said(app.link_item(no_kind).await).1, "target_kind is required");

    let dismiss = pb::DismissLinkRequest {
        item_id: local.item_id.clone(),
        target_kind: SESSION.into(),
        target_ref: "s-1".to_owned(),
        ..Default::default()
    };
    let dismissed = app.dismiss_item(dismiss).await.unwrap();
    assert_eq!(dismissed.link.state, pb::WorkItemLinkState::WORK_ITEM_LINK_STATE_DISMISSED);
    host.stop().await;
}

#[tokio::test]
async fn my_list_drops_a_jira_item_whose_link_is_dismissed() {
    let (host, app, workspace) = started().await;
    configure_jira(&host);
    let url = "https://acme.atlassian.net/browse/ACME-7".to_owned();
    let jira = app.link_item(link(ItemRef::Url(url), &workspace, "s-1")).await.unwrap().link.item_id.clone();
    let listed = async |view: pb::WorkItemListView| {
        let response = app.list_items(pb::ListWorkItemsRequest { view: view.into(), ..Default::default() }).await.unwrap();
        response.items.iter().map(|item| item.item_id.clone()).collect::<Vec<_>>()
    };
    let (all, mine) = (pb::WorkItemListView::WORK_ITEM_LIST_VIEW_ALL, pb::WorkItemListView::WORK_ITEM_LIST_VIEW_MINE);
    assert_eq!(listed(mine).await, std::slice::from_ref(&jira));

    let dismiss =
        pb::DismissLinkRequest { item_id: jira.clone(), target_kind: SESSION.into(), target_ref: "s-1".to_owned(), ..Default::default() };
    app.dismiss_item(dismiss).await.unwrap();
    assert_eq!(listed(all).await, std::slice::from_ref(&jira));
    assert!(listed(mine).await.is_empty());
    host.stop().await;
}

fn roots(item: &str, revision: u64, roots: &[(&str, &str, &str)]) -> pb::SetWorkItemRootsRequest {
    let roots = roots.iter().map(|(name, path, access)| pb::WorkItemRootInput {
        root_name: (*name).to_owned(),
        path: (*path).to_owned(),
        access: (*access).to_owned(),
        ..Default::default()
    });
    pb::SetWorkItemRootsRequest { item_id: item.to_owned(), expected_revision: revision, roots: roots.collect(), ..Default::default() }
}

#[tokio::test]
async fn a_missing_root_is_added_to_the_workspace_and_only_after_every_check() {
    let (host, app, workspace) = started().await;
    let made = item(&app, &workspace, "c1", "Rooted").await;
    let id = made.item_id.as_str();
    let project = host.path("home/project");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&project).unwrap();
    let project = project.to_str().unwrap().to_owned();
    let stale = said(app.set_roots(roots(id, 9, &[("api", &project, "")])).await);
    assert_eq!(stale, ("failed_precondition", "work item revision conflict".to_owned()));
    for (input, message) in [
        (vec![("api", project.as_str(), ""), ("web", "relative", "")], "missing root web requires an absolute path"),
        (vec![("api", project.as_str(), ""), ("web", "", "")], "root web is not in the work item's workspace"),
        (vec![("api", project.as_str(), "admin")], "root access must be ro or rw"),
        (vec![("api", project.as_str(), ""), (" api", project.as_str(), "")], "duplicate root_name: api"),
        (vec![(" ", project.as_str(), "")], "root_name is required"),
    ] {
        assert_eq!(said(app.set_roots(roots(id, 1, &input)).await).1, message);
    }
    let names: Vec<String> = (0..257).map(|number| format!("r{number}")).collect();
    let many: Vec<_> = names.iter().map(|name| (name.as_str(), project.as_str(), "")).collect();
    assert_eq!(said(app.set_roots(roots(id, 1, &many)).await), ("invalid_argument", "set work item roots".to_owned()));
    assert_eq!(workspace_of(&app, &workspace).await.roots.len(), 0, "a refused list adds nothing");

    let set = app.set_roots(roots(id, 1, &[("api", &project, "ro")])).await.unwrap();
    let set = set.item.as_option().unwrap();
    assert_eq!((set.roots.clone(), set.revision), (vec!["api".to_owned()], 2));
    assert_eq!(workspace_of(&app, &workspace).await.roots[0].access, "ro");
    // A root the workspace has needs no path.
    app.set_roots(roots(id, 2, &[("api", "", "")])).await.unwrap();
    assert_eq!(workspace_of(&app, &workspace).await.roots.len(), 1);

    let long = "n".repeat(513);
    let refused = said(app.set_roots(roots(id, 3, &[(&long, &project, "")])).await);
    assert_eq!(refused, ("invalid_argument", "set work item roots".to_owned()));
    assert_eq!(workspace_of(&app, &workspace).await.roots.len(), 1, "a name the store refuses adds nothing");

    let denied = said(app.set_roots(roots(id, 3, &[("gone", "/nonexistent/fugue-628", "")])).await);
    assert_eq!(denied.1, "add root gone");
    assert_eq!(read(&app, id).await.revision, 3);

    let docs = host.path("home/docs");
    fs::DirBuilder::new().mode(0o700).create(&docs).unwrap();
    app.set_roots(roots(id, 3, &[("docs", docs.to_str().unwrap(), "")])).await.unwrap();
    assert_eq!(workspace_of(&app, &workspace).await.roots[1].access, "rw", "a root with no access given");
    host.stop().await;
}

/// Stores a session whose plan is at its second step.
pub(in crate::services) async fn plan(host: &super::Host, session: &str, steps: &[&str]) {
    let records = host.core.transcripts.records();
    let stored = Session {
        id: session.to_owned(),
        vendor: "claude".to_owned(),
        account_id: "account".to_owned(),
        role: "lead".to_owned(),
        state: "starting".to_owned(),
        ..Session::default()
    };
    records.create_session(stored).await.unwrap();
    let turn = StoreEvent { turn_id: "t".to_owned(), ..StoreEvent::new("VendorTurnStarted") };
    let at = records.snapshot(session).await.unwrap().last_sequence;
    let at = records.append(session, at, turn).await.unwrap();
    let content = serde_json::json!({ "Steps": steps }).to_string();
    let item = Item {
        id: "plan".to_owned(),
        turn_id: "t".to_owned(),
        kind: "plan".to_owned(),
        content: Some(Secret::new(content.into_bytes())),
        metadata: ItemMetadata { current_step: 2, ..ItemMetadata::default() },
        ..Item::default()
    };
    let event = StoreEvent { item: Some(item), ..StoreEvent::new("TranscriptItemRecorded") };
    records.append(session, at, event).await.unwrap();
}

#[tokio::test]
async fn a_linked_session_shows_its_plan_masked_and_nothing_while_locked() {
    let (host, app, workspace) = started().await;
    let secret = "plum-orchard-seven";
    let put = secretspb::PutSecretRequest {
        command_id: "p1".to_owned(),
        scope_kind: secretspb::SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL.into(),
        name: "token".to_owned(),
        value: secret.as_bytes().to_vec(),
        ..Default::default()
    };
    app.put_secret(put).await.unwrap();
    plan(&host, "s-1", &["read", &format!("use {secret}"), "ship"]).await;
    let made = item(&app, &workspace, "c1", "Planned").await;
    for target in ["s-1", "s-without-a-session"] {
        app.link_item(link(ItemRef::ItemId(made.item_id.clone()), "", target)).await.unwrap();
    }

    let got = read(&app, &made.item_id).await;
    assert_eq!(got.session_plans.len(), 1);
    let shown = &got.session_plans[0];
    assert_eq!((shown.session_id.as_str(), shown.item_id.as_str()), ("s-1", "plan"));
    assert!(shown.updated_at.is_set());
    let steps: Vec<_> = shown.steps.iter().map(|step| (step.text.as_str(), step.status.as_str())).collect();
    assert_eq!(steps[0], ("read", "done"));
    assert!(steps[1].0.starts_with("use ") && !steps[1].0.contains(secret), "{}", steps[1].0);
    assert_eq!((steps[1].1, steps[2]), ("in_progress", ("ship", "pending")));

    // A dismissed link shows no plan.
    let dismiss = pb::DismissLinkRequest {
        item_id: made.item_id.clone(),
        target_kind: SESSION.into(),
        target_ref: "s-1".to_owned(),
        ..Default::default()
    };
    app.dismiss_item(dismiss).await.unwrap();
    assert!(read(&app, &made.item_id).await.session_plans.is_empty());
    app.link_item(link(ItemRef::ItemId(made.item_id.clone()), "", "s-1")).await.unwrap();
    assert_eq!(read(&app, &made.item_id).await.session_plans.len(), 1);
    host.core.vault.lock();
    assert!(read(&app, &made.item_id).await.session_plans.is_empty());
    host.stop().await;
}
