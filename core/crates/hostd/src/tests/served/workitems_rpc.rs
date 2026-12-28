//! The work item service: who may call, the life of a local item, what a locked vault refuses,
//! revisions, replayed commands and the topic.

use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_proto::generated::fugue::workspace::v1 as workspacepb;
use fugue_rpc::CallError;
use fugue_storage::db_error;

use super::{Client, Host, Setup, DEADLINE};
use crate::events::Cursor;

/// The calls of the service: a method, its request and its answer.
macro_rules! calls {
    ($($name:ident($request:ident) -> $response:ident = $method:literal;)+) => {
        impl Client {
            $(pub(super) async fn $name(&self, request: pb::$request) -> Result<pb::$response, CallError> {
                let procedure = concat!("/fugue.workitems.v1.WorkItemService/", $method);
                self.0.unary(procedure, request, Some(DEADLINE)).await
            })+
        }
    };
}

calls! {
    list_items(ListWorkItemsRequest) -> ListWorkItemsResponse = "ListWorkItems";
    get_item(GetWorkItemRequest) -> GetWorkItemResponse = "GetWorkItem";
    create_item(CreateLocalWorkItemRequest) -> CreateLocalWorkItemResponse = "CreateLocalWorkItem";
    link_item(LinkWorkItemRequest) -> LinkWorkItemResponse = "LinkWorkItem";
    dismiss_item(DismissLinkRequest) -> DismissLinkResponse = "DismissLink";
    set_roots(SetWorkItemRootsRequest) -> SetWorkItemRootsResponse = "SetWorkItemRoots";
    update_steps(UpdateStepsRequest) -> UpdateStepsResponse = "UpdateSteps";
    update_note(UpdateNoteRequest) -> UpdateNoteResponse = "UpdateNote";
    set_status(SetLocalStatusRequest) -> SetLocalStatusResponse = "SetLocalStatus";
    archive_item(ArchiveWorkItemRequest) -> ArchiveWorkItemResponse = "ArchiveWorkItem";
    restore_item(RestoreWorkItemRequest) -> RestoreWorkItemResponse = "RestoreWorkItem";
    refresh_items(RefreshWorkItemsRequest) -> RefreshWorkItemsResponse = "RefreshWorkItems";
}

impl Client {
    pub(in crate::services) async fn create_workspace(&self, name: &str) -> workspacepb::Workspace {
        let request = workspacepb::CreateWorkspaceRequest { name: name.to_owned(), ..Default::default() };
        let procedure = "/fugue.workspace.v1.WorkspaceService/CreateWorkspace";
        let response: workspacepb::CreateWorkspaceResponse = self.0.unary(procedure, request, Some(DEADLINE)).await.unwrap();
        response.workspace.as_option().unwrap().clone()
    }
}

/// A host with an unlocked vault, its app client and one workspace.
pub(super) async fn started() -> (Host, Client, String) {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let workspace = app.create_workspace("Payment Rework").await.id;
    (host, app, workspace)
}

pub(super) fn new_item(workspace: &str, command: &str, title: &str) -> pb::CreateLocalWorkItemRequest {
    pb::CreateLocalWorkItemRequest {
        command_id: command.to_owned(),
        workspace_id: workspace.to_owned(),
        title: title.to_owned(),
        ..Default::default()
    }
}

pub(super) async fn item(client: &Client, workspace: &str, command: &str, title: &str) -> pb::WorkItem {
    let made = client.create_item(new_item(workspace, command, title)).await.unwrap();
    made.item.as_option().unwrap().clone()
}

pub(super) async fn read(client: &Client, id: &str) -> pb::WorkItem {
    let got = client.get_item(pb::GetWorkItemRequest { item_id: id.to_owned(), ..Default::default() }).await.unwrap();
    got.item.as_option().unwrap().clone()
}

/// The code and the sentence of a refusal.
pub(super) fn said<T: std::fmt::Debug>(result: Result<T, CallError>) -> (&'static str, String) {
    let error = result.unwrap_err();
    (error.code, error.host_message.unwrap_or_default())
}

fn status(item: &str, revision: u64, status: pb::WorkItemStatusCategory) -> pb::SetLocalStatusRequest {
    pb::SetLocalStatusRequest {
        item_id: item.to_owned(),
        expected_revision: revision,
        status_category: status.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn every_call_needs_a_lease_and_every_client_of_the_machine_has_one() {
    let host = Host::start(Setup::default()).await;
    let stranger = host.connect().await;
    let denied = [
        stranger.list_items(Default::default()).await.map(drop),
        stranger.get_item(Default::default()).await.map(drop),
        stranger.create_item(Default::default()).await.map(drop),
        stranger.link_item(Default::default()).await.map(drop),
        stranger.dismiss_item(Default::default()).await.map(drop),
        stranger.set_roots(Default::default()).await.map(drop),
        stranger.update_steps(Default::default()).await.map(drop),
        stranger.update_note(Default::default()).await.map(drop),
        stranger.set_status(Default::default()).await.map(drop),
        stranger.archive_item(Default::default()).await.map(drop),
        stranger.restore_item(Default::default()).await.map(drop),
        stranger.refresh_items(Default::default()).await.map(drop),
    ];
    for (at, refused) in denied.into_iter().enumerate() {
        assert_eq!(refused.unwrap_err().code, "permission_denied", "call {at}");
    }
    for kind in [
        hostpb::ClientKind::CLIENT_KIND_APP,
        hostpb::ClientKind::CLIENT_KIND_APP_BACKGROUND,
        hostpb::ClientKind::CLIENT_KIND_TUI,
        hostpb::ClientKind::CLIENT_KIND_CLI,
    ] {
        let client = host.client(kind).await;
        assert!(client.list_items(Default::default()).await.unwrap().items.is_empty());
    }
    host.stop().await;
}

#[tokio::test]
async fn a_command_runs_once_and_its_retry_gets_the_item_as_it_is_now() {
    let (host, app, workspace) = started().await;
    let made = item(&app, &workspace, "c1", "Reconcile the ledger").await;
    assert_eq!((made.key.as_str(), made.board_key.as_str(), made.revision), ("PR-1", "PR-1", 1));
    assert_eq!((made.title.as_str(), made.vault_locked), ("Reconcile the ledger", false));
    app.set_status(status(&made.item_id, 1, pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_DONE)).await.unwrap();

    let again = item(&app, &workspace, "c1", "Reconcile the ledger").await;
    assert_eq!((again.item_id.as_str(), again.revision), (made.item_id.as_str(), 2));
    let other = said(app.create_item(new_item(&workspace, "c1", "Another")).await);
    assert_eq!(other, ("invalid_argument", "command_id was already used for a different create work item command".to_owned()));

    // Retries that run beside each other make one item.
    let (first, second) = tokio::join!(item(&app, &workspace, "c2", "Twice"), item(&app, &workspace, "c2", "Twice"));
    assert_eq!(first.item_id, second.item_id);
    assert_eq!(app.list_items(Default::default()).await.unwrap().items.len(), 2);

    // A command that failed leaves its id free.
    let failed = said(app.create_item(new_item("nowhere", "c3", "Lost")).await);
    assert_eq!(failed, ("not_found", "workspace was not found".to_owned()));
    item(&app, &workspace, "c3", "Found").await;

    assert_eq!(said(app.create_item(new_item(&workspace, "", "x")).await).1, "command_id is required");
    assert_eq!(said(app.create_item(new_item("  ", "c4", "x")).await).1, "workspace_id is required");
    let empty = said(app.create_item(new_item(&workspace, "c5", "  ")).await);
    assert_eq!(empty, ("invalid_argument", "create local work item".to_owned()));
    host.stop().await;
}

#[tokio::test]
async fn a_locked_vault_refuses_what_carries_sealed_content() {
    let (host, app, workspace) = started().await;
    let made = item(&app, &workspace, "c1", "Sealed title").await;
    app.update_note(pb::UpdateNoteRequest { item_id: made.item_id.clone(), markdown: "sealed note".to_owned(), ..Default::default() })
        .await
        .unwrap();
    host.core.vault.lock();

    let got = read(&app, &made.item_id).await;
    assert_eq!((got.vault_locked, got.title.as_str(), got.note.is_set(), got.steps.len()), (true, "", false, 0));
    let listed = app.list_items(Default::default()).await.unwrap();
    assert_eq!((listed.items[0].vault_locked, listed.items[0].title.as_str()), (true, ""));
    let locked = "failed_precondition";
    assert_eq!(said(app.create_item(new_item(&workspace, "c2", "x")).await), (locked, "create local work item".to_owned()));
    let note = pb::UpdateNoteRequest { item_id: made.item_id.clone(), expected_revision: 1, ..Default::default() };
    assert_eq!(said(app.update_note(note).await), (locked, "update note".to_owned()));
    let steps = pb::UpdateStepsRequest { item_id: made.item_id.clone(), expected_revision: got.revision, ..Default::default() };
    assert_eq!(said(app.update_steps(steps).await), (locked, "update steps".to_owned()));
    assert!(!host.log().contains("sealed"), "{}", host.log());
    host.stop().await;
}

#[tokio::test]
async fn changes_name_the_revision_they_read() {
    let (host, app, workspace) = started().await;
    let made = item(&app, &workspace, "c1", "Steps").await;
    let id = made.item_id.clone();
    let steps = pb::UpdateStepsRequest {
        item_id: id.clone(),
        expected_revision: 1,
        steps: vec![pb::WorkItemStepInput { content: "first".to_owned(), done: true, ..Default::default() }],
        ..Default::default()
    };
    let updated = app.update_steps(steps.clone()).await.unwrap();
    let updated = updated.item.as_option().unwrap();
    assert_eq!((updated.revision, updated.steps[0].content.as_str(), updated.steps[0].done), (2, "first", true));
    assert_eq!(said(app.update_steps(steps).await), ("failed_precondition", "update steps".to_owned()));

    let none = status(&id, 2, pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED);
    assert_eq!(said(app.set_status(none).await), ("invalid_argument", "status_category is required".to_owned()));
    let archived = app.archive_item(pb::ArchiveWorkItemRequest { item_id: id.clone(), expected_revision: 2, ..Default::default() });
    assert!(archived.await.unwrap().item.as_option().unwrap().archived_at.is_set());
    assert!(app.list_items(Default::default()).await.unwrap().items.is_empty());
    let all = pb::ListWorkItemsRequest { include_archived: true, ..Default::default() };
    assert_eq!(app.list_items(all).await.unwrap().items.len(), 1);
    let restored = app.restore_item(pb::RestoreWorkItemRequest { item_id: id.clone(), expected_revision: 3, ..Default::default() });
    assert!(!restored.await.unwrap().item.as_option().unwrap().archived_at.is_set());

    let unknown = pb::GetWorkItemRequest { item_id: "nothing".to_owned(), ..Default::default() };
    assert_eq!(said(app.get_item(unknown).await), ("not_found", "get work item".to_owned()));
    let view = pb::ListWorkItemsRequest { view: 9.into(), ..Default::default() };
    assert_eq!(said(app.list_items(view).await).1, "unknown list view");
    host.stop().await;
}

#[tokio::test]
async fn the_topic_follows_the_journal_and_shows_no_title_while_locked() {
    let (host, app, workspace) = started().await;
    let mut live = host.core.hub.subscribe("workitems", None).await.unwrap();
    let (snapshot, seq) = live.take_snapshot().unwrap();
    assert_eq!((String::from_utf8(snapshot).unwrap().as_str(), seq), (r#"{"vault_locked":false,"items":[]}"#, 0));

    let made = item(&app, &workspace, "c1", "Titled").await;
    app.archive_item(pb::ArchiveWorkItemRequest { item_id: made.item_id.clone(), expected_revision: 1, ..Default::default() })
        .await
        .unwrap();
    let mut events = Vec::new();
    for _ in 0..2 {
        let event = live.next().await.unwrap();
        events.push((event.kind, event.seq, String::from_utf8(event.payload.to_vec()).unwrap()));
    }
    assert_eq!((events[0].0, events[0].1, events[1].0, events[1].1), ("work_item_created", 1, "work_item_archived", 2));
    let named = format!(r#"{{"item_id":"{}","workspace_id":"{workspace}","kind":"work_item_created","at":""#, made.item_id);
    assert!(events[0].2.starts_with(&named) && events[0].2.ends_with(r#"Z"}"#), "{}", events[0].2);
    assert!(!events[0].2.contains("Titled"));

    // A client that comes back is sent what it missed.
    let incarnation = host.core.hub.incarnation().to_owned();
    let cursor = Cursor { topic: "workitems", incarnation: &incarnation, sequence: 1 };
    let mut back = host.core.hub.subscribe("workitems", Some(cursor)).await.unwrap();
    assert!(back.take_snapshot().is_none());
    let missed = back.next().await.unwrap();
    assert_eq!((missed.kind, missed.seq), ("work_item_archived", 2));

    let open = host.core.hub.subscribe("workitems", None).await.unwrap().take_snapshot().unwrap();
    let open = (String::from_utf8(open.0).unwrap(), open.1);
    assert!(open.0.contains(r#""archived":true"#) && open.0.ends_with(r#""title":"Titled"}]}"#), "{}", open.0);
    assert_eq!(open.1, 2);
    host.core.vault.lock();
    let locked = host.core.hub.subscribe("workitems", None).await.unwrap().take_snapshot().unwrap().0;
    let locked = String::from_utf8(locked).unwrap();
    assert!(locked.starts_with(r#"{"vault_locked":true,"#) && !locked.contains("Titled"), "{locked}");
    host.stop().await;
}

#[tokio::test]
async fn a_client_from_before_the_first_change_is_sent_the_snapshot_once_that_change_is_gone() {
    let (host, app, workspace) = started().await;
    item(&app, &workspace, "c1", "One").await;
    item(&app, &workspace, "c2", "Two").await;
    let incarnation = host.core.hub.incarnation().to_owned();
    let from = |sequence| Some(Cursor { topic: "workitems", incarnation: &incarnation, sequence });
    let mut whole = host.core.hub.subscribe("workitems", from(0)).await.unwrap();
    assert!(whole.take_snapshot().is_none());
    assert_eq!(whole.next().await.unwrap().seq, 1);

    let prune = "DELETE FROM work_item_events WHERE seq = 1";
    host.core.store.call(move |conn| conn.execute(prune, []).map_err(|err| db_error("prune", err))).await.unwrap();
    let mut late = host.core.hub.subscribe("workitems", from(0)).await.unwrap();
    assert_eq!(late.take_snapshot().map(|(_, seq)| seq), Some(2));
    // Who saw the first change misses nothing.
    let mut after = host.core.hub.subscribe("workitems", from(1)).await.unwrap();
    assert!(after.take_snapshot().is_none());
    assert_eq!(after.next().await.unwrap().seq, 2);
    host.stop().await;
}

#[tokio::test]
async fn a_note_and_a_status_are_read_back_and_the_list_filters_by_them() {
    let (host, app, workspace) = started().await;
    let other = app.create_workspace("Other").await.id;
    let first = item(&app, &workspace, "c1", "First").await;
    let second = item(&app, &other, "c2", "Second").await;
    let note = pb::UpdateNoteRequest { item_id: first.item_id.clone(), markdown: "# Found\n- a leak".to_owned(), ..Default::default() };
    app.update_note(note).await.unwrap();
    let got = read(&app, &first.item_id).await;
    assert_eq!((got.note.markdown.as_str(), got.note.revision), ("# Found\n- a leak", 1));

    let done = pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_DONE;
    app.set_status(status(&first.item_id, got.revision, done)).await.unwrap();
    assert_eq!(read(&app, &first.item_id).await.status_category.as_known(), Some(done));

    let listed = async |request: pb::ListWorkItemsRequest| {
        let response = app.list_items(request).await.unwrap();
        (response.items.iter().map(|item| item.item_id.clone()).collect::<Vec<_>>(), response.next_cursor)
    };
    let ids = async |request| listed(request).await.0;
    let by_status = |status: pb::WorkItemStatusCategory| pb::ListWorkItemsRequest { status_category: status.into(), ..Default::default() };
    assert_eq!(ids(by_status(done)).await, std::slice::from_ref(&first.item_id));
    let todo = pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_TODO;
    assert_eq!(ids(by_status(todo)).await, std::slice::from_ref(&second.item_id));
    let by_workspace = pb::ListWorkItemsRequest { workspace_id: other.clone(), ..Default::default() };
    assert_eq!(ids(by_workspace).await, std::slice::from_ref(&second.item_id));
    let (page, cursor) = listed(pb::ListWorkItemsRequest { limit: 1, ..Default::default() }).await;
    assert!(page.len() == 1 && !cursor.is_empty());
    let (rest, last) = listed(pb::ListWorkItemsRequest { limit: 1, cursor, ..Default::default() }).await;
    assert!(rest.len() == 1 && rest != page && last.is_empty());
    host.stop().await;
}

#[tokio::test]
async fn an_unknown_item_or_target_kind_is_refused_and_roots_can_all_be_cleared() {
    let (host, app, workspace) = started().await;
    let made = item(&app, &workspace, "c1", "Roots").await;
    let link = pb::LinkWorkItemRequest {
        item_ref: Some(pb::link_work_item_request::ItemRef::ItemId(made.item_id.clone())),
        target_kind: 9.into(),
        target_ref: "s-1".to_owned(),
        ..Default::default()
    };
    assert_eq!(said(app.link_item(link).await), ("invalid_argument", "unknown target_kind".to_owned()));
    let dismiss = pb::DismissLinkRequest { item_id: made.item_id.clone(), target_kind: 9.into(), ..Default::default() };
    assert_eq!(said(app.dismiss_item(dismiss).await), ("invalid_argument", "unknown target_kind".to_owned()));

    let nothing = || "nothing".to_owned();
    let done = pb::WorkItemStatusCategory::WORK_ITEM_STATUS_CATEGORY_DONE;
    assert_eq!(said(app.set_status(status("nothing", 1, done)).await), ("not_found", "set local status".to_owned()));
    let archive = pb::ArchiveWorkItemRequest { item_id: nothing(), expected_revision: 1, ..Default::default() };
    assert_eq!(said(app.archive_item(archive).await), ("not_found", "archive work item".to_owned()));
    let note = pb::UpdateNoteRequest { item_id: nothing(), markdown: "x".to_owned(), ..Default::default() };
    assert_eq!(said(app.update_note(note).await), ("not_found", "update note".to_owned()));

    let folder = host.path("home/repo");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&folder).unwrap();
    let root = pb::WorkItemRootInput { root_name: "repo".to_owned(), path: folder.display().to_string(), ..Default::default() };
    let set = |revision, roots| pb::SetWorkItemRootsRequest {
        item_id: made.item_id.clone(),
        expected_revision: revision,
        roots,
        ..Default::default()
    };
    app.set_roots(set(1, vec![root])).await.unwrap();
    assert_eq!(read(&app, &made.item_id).await.roots, ["repo"]);
    app.set_roots(set(2, Vec::new())).await.unwrap();
    let cleared = read(&app, &made.item_id).await;
    assert!(cleared.roots.is_empty() && cleared.revision == 3);
    host.stop().await;
}
