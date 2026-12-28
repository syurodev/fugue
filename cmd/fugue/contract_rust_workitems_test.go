package main

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/workspace"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// fugue.workitems.v1 and the workitems topic: the calls on stored items, who is
// refused what, and what a locked vault shows (FUG-628). Neither host has a gh
// here; contract_rust_workitems_pr_test.go fakes one.

const (
	workitemsTopic = "workitems"
	noSuchItem     = "no-such-item"
	// jiraConfig is the config.toml of the host: one Jira site and project.
	jiraConfig  = "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"ACME\"]\n"
	planSession = "planner"
	planItem    = "plan-item"
	planSecret  = "quartz-meadow-nine"
)

const (
	todo       = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO
	inProgress = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS
	done       = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE
	toSession  = workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION
)

func workitemCases() []contractCase {
	return []contractCase{
		{name: "work items are refused", seed: seedWorkItems, run: runWorkItemRefusals},
	}
}

// seedWorkItems stores the keyring and a workspace. It has no root: the path of
// one below the scratch directory would differ between the hosts.
func seedWorkItems(t *testing.T, dataDir string) {
	t.Helper()
	seedKeyring(t, dataDir)
	home := filepath.Dir(dataDir)
	db := openGoStore(t, dataDir)
	defer closeGoStore(t, db)
	fugueHome := filepath.Join(home, "f")
	paths := workspace.Paths{FugueHome: fugueHome, WorkspacesDir: filepath.Join(fugueHome, "workspaces"), DataDir: dataDir}
	service := workspace.NewService(paths, db.DB(), secretsClock(), ids.NewSequence("contract-ws"))
	made, err := service.CreateWorkspace(t.Context(), workspace.CreateWorkspaceRequest{Name: "work items", HomeDir: filepath.Join(home, "h")})
	if err != nil || made.ID != contractWorkspace {
		t.Fatalf("CreateWorkspace: %v", err)
	}
}

// workItemHost is the app's connection to a host and its work item calls.
type workItemHost struct {
	h      *contractHost
	conn   *contractConn
	client workitemsv1connect.WorkItemServiceClient
}

func (h *contractHost) workItems() *workItemHost {
	h.t.Helper()
	h.values.workitems = true
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	return &workItemHost{h: h, conn: conn, client: workitemsv1connect.NewWorkItemServiceClient(conn.hc, probeBaseURL)}
}

// watch subscribes to the topic and records its snapshot.
func (w *workItemHost) watch(step string) *contractStream {
	w.h.t.Helper()
	events := contractOpen(w.h, w.conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: workitemsTopic})
	w.h.record(step, events.next())
	return events
}

func (w *workItemHost) list(step string, req *workitemsv1.ListWorkItemsRequest) {
	w.h.t.Helper()
	contractCall(w.h, step, w.client.ListWorkItems, req)
}

func (w *workItemHost) get(step, id string) *workitemsv1.GetWorkItemResponse {
	w.h.t.Helper()
	return contractCall(w.h, step, w.client.GetWorkItem, &workitemsv1.GetWorkItemRequest{ItemId: id})
}

func runWorkItemRefusals(h *contractHost) {
	unhelloed := workitemsv1connect.NewWorkItemServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unhelloed.ListWorkItems, &workitemsv1.ListWorkItemsRequest{})
	contractCall(h, "get before hello", unhelloed.GetWorkItem, &workitemsv1.GetWorkItemRequest{})
	contractCall(h, "create before hello", unhelloed.CreateLocalWorkItem, &workitemsv1.CreateLocalWorkItemRequest{})
	contractCall(h, "link before hello", unhelloed.LinkWorkItem, &workitemsv1.LinkWorkItemRequest{})
	contractCall(h, "dismiss before hello", unhelloed.DismissLink, &workitemsv1.DismissLinkRequest{})
	contractCall(h, "roots before hello", unhelloed.SetWorkItemRoots, &workitemsv1.SetWorkItemRootsRequest{})
	contractCall(h, "steps before hello", unhelloed.UpdateSteps, &workitemsv1.UpdateStepsRequest{})
	contractCall(h, "note before hello", unhelloed.UpdateNote, &workitemsv1.UpdateNoteRequest{})
	contractCall(h, "status before hello", unhelloed.SetLocalStatus, &workitemsv1.SetLocalStatusRequest{})
	contractCall(h, "archive before hello", unhelloed.ArchiveWorkItem, &workitemsv1.ArchiveWorkItemRequest{})
	contractCall(h, "restore before hello", unhelloed.RestoreWorkItem, &workitemsv1.RestoreWorkItemRequest{})

	w := h.workItems()
	w.watch("topic while locked")
	w.list("empty list", &workitemsv1.ListWorkItemsRequest{})
	w.list("unknown view", &workitemsv1.ListWorkItemsRequest{View: 9})
	w.list("unknown status", &workitemsv1.ListWorkItemsRequest{StatusCategory: 9, View: 9})
	w.list("bad cursor", &workitemsv1.ListWorkItemsRequest{Cursor: "%"})
	w.get("unknown item", noSuchItem)
	create := func(step string, req *workitemsv1.CreateLocalWorkItemRequest) {
		contractCall(h, step, w.client.CreateLocalWorkItem, req)
	}
	create("create without a command", &workitemsv1.CreateLocalWorkItemRequest{WorkspaceId: contractWorkspace, Title: "x"})
	create("create of no status", &workitemsv1.CreateLocalWorkItemRequest{StatusCategory: 9})
	create("create without a workspace", &workitemsv1.CreateLocalWorkItemRequest{CommandId: "a", WorkspaceId: " ", Title: "x"})
	create("create in no workspace", &workitemsv1.CreateLocalWorkItemRequest{CommandId: "b", WorkspaceId: "nowhere", Title: "x"})
	create("create while locked", &workitemsv1.CreateLocalWorkItemRequest{CommandId: "c", WorkspaceId: contractWorkspace, Title: "x"})
	h.unlock(w.conn)
	create("create without a title", &workitemsv1.CreateLocalWorkItemRequest{CommandId: "d", WorkspaceId: contractWorkspace, Title: " "})
	create("create of a long title", &workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "e", WorkspaceId: contractWorkspace, Title: strings.Repeat("é", 501),
	})
	contractCall(h, "status of nothing", w.client.SetLocalStatus, &workitemsv1.SetLocalStatusRequest{ItemId: noSuchItem})
	contractCall(h, "status unknown", w.client.SetLocalStatus, &workitemsv1.SetLocalStatusRequest{ItemId: noSuchItem, StatusCategory: 9})
	contractCall(h, "status of no item", w.client.SetLocalStatus,
		&workitemsv1.SetLocalStatusRequest{ItemId: noSuchItem, StatusCategory: done})
	contractCall(h, "archive of no item", w.client.ArchiveWorkItem, &workitemsv1.ArchiveWorkItemRequest{ItemId: noSuchItem})
	contractCall(h, "restore of no item", w.client.RestoreWorkItem, &workitemsv1.RestoreWorkItemRequest{ItemId: noSuchItem})
	contractCall(h, "steps of no item", w.client.UpdateSteps, &workitemsv1.UpdateStepsRequest{ItemId: noSuchItem})
	// An empty note is left out here: the Go host refuses to seal it before it looks for the item (FUG-628 part 1).
	contractCall(h, "note of no item", w.client.UpdateNote, &workitemsv1.UpdateNoteRequest{ItemId: noSuchItem, Markdown: "x"})
	contractCall(h, "roots of no item", w.client.SetWorkItemRoots, &workitemsv1.SetWorkItemRootsRequest{ItemId: noSuchItem})
	contractCall(h, "dismiss without a kind", w.client.DismissLink, &workitemsv1.DismissLinkRequest{ItemId: noSuchItem})
	contractCall(h, "dismiss of an unknown kind", w.client.DismissLink, &workitemsv1.DismissLinkRequest{TargetKind: 9})
	contractCall(h, "dismiss of nothing", w.client.DismissLink,
		&workitemsv1.DismissLinkRequest{ItemId: noSuchItem, TargetKind: toSession, TargetRef: "s"})
}
