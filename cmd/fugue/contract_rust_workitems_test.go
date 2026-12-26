package main

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
	"github.com/syurodev/fugue/internal/workspace"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// fugue.workitems.v1 and the workitems topic: the calls on stored items, who is
// refused what, and what a locked vault shows (FUG-628). No pull request is
// read by fugue-hostd and RefreshWorkItems is not served: both are pinned.

const (
	workitemsTopic = "workitems"
	noSuchItem     = "no-such-item"
	// sharedRoot is a directory every machine has, so that both hosts store the
	// same configuration.
	sharedRoot = "/usr/share"
	// jiraConfig is the config.toml of the host: one Jira site and project.
	jiraConfig  = "[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"ACME\"]\n"
	planSession = "planner"
	planItem    = "plan-item"
	planSecret  = "quartz-meadow-nine"
	ghHint      = "Install GitHub CLI (gh) and run 'gh auth login' to see pull requests and CI status."
)

const (
	todo       = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO
	inProgress = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS
	done       = workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE
	toSession  = workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION
)

func workitemCases() []contractCase {
	refresh := contractGap{
		step: "refresh", goWant: `{"message":{"prReaderState":"WORK_ITEM_PR_READER_STATE_GH_MISSING","prReaderHint":"` + ghHint + `"}}`,
		rustWant: `{"code":"unimplemented","details":[],"message":"method not found: fugue.workitems.v1.WorkItemService/RefreshWorkItems"}`,
	}
	return []contractCase{
		{name: "work items are refused", seed: seedWorkItems, run: runWorkItemRefusals},
		{name: "work items live and change", seed: seedWorkItems, run: runWorkItemLife, gaps: []contractGap{refresh}},
		{name: "work items are linked and rooted", hostConfig: jiraConfig, seed: seedWorkItems, run: runWorkItemLinks},
		{name: "a work item shows the plans of its sessions", seed: seedWorkItemPlans, run: runWorkItemPlans},
		{name: "work items show the snapshot the go host stored", hostConfig: jiraConfig, seed: seedWorkItemSnapshot, run: runWorkItemSnapshot},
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

// seedWorkItemPlans adds a session with a plan at its second step, and a stored
// secret that the plan names.
func seedWorkItemPlans(t *testing.T, dataDir string) {
	t.Helper()
	seedWorkItems(t, dataDir)
	db := openGoStore(t, dataDir)
	secrets := secretstore.New(db.DB(), unlockedGo(t, db), secretsClock(), ids.NewSequence("plan-secret-"))
	if _, _, err := secrets.PutSecret(t.Context(), "global", "", "token", "", []byte(planSecret)); err != nil {
		t.Fatalf("PutSecret: %v", err)
	}
	closeGoStore(t, db)
	content, err := json.Marshal(transcript.PlanContent{Steps: []string{"read", "use " + planSecret, "ship"}})
	if err != nil {
		t.Fatal(err)
	}
	results := runGo(t, dataDir, []vendorOp{
		createOp(&vendorstore.Session{
			ID: planSession, Vendor: app.VendorClaude, AccountID: parityAccount, Role: parityRole, State: vendorstore.StateStarting,
		}),
		appendOp(planSession, 1,
			&vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: "t1", State: vendorstore.StateRunning},
			&vendorstore.Event{Type: vendorstore.TranscriptItemRecorded, Item: &vendorstore.Item{
				ID: planItem, TurnID: "t1", Kind: vendorstore.KindPlan, Metadata: vendorstore.ItemMetadata{CurrentStep: 2}, Content: content,
			}},
			&vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: "t1", Outcome: vendorstore.OutcomeCompleted},
		),
		appendOp(planSession, 4, &vendorstore.Event{Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopProved}),
	})
	for i, result := range results {
		if !strings.HasPrefix(result, "result ok ") {
			t.Fatalf("seed operation %d: %s", i, result)
		}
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

func (w *workItemHost) vault() vaultv1connect.VaultServiceClient {
	return vaultv1connect.NewVaultServiceClient(w.conn.hc, probeBaseURL)
}

// watch subscribes to the topic and records its snapshot.
func (w *workItemHost) watch(step string) *contractStream {
	w.h.t.Helper()
	events := contractOpen(w.h, w.conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: workitemsTopic})
	w.h.record(step, events.next())
	return events
}

// readerAnswer is an answer that says whether pull requests can be read.
type readerAnswer interface {
	proto.Message
	GetPrReaderState() workitemsv1.WorkItemPRReaderState
	GetPrReaderHint() string
}

// withoutReader records an answer without its two fields about pull requests,
// once they were what each host is known to say: the Go host has no gh here,
// and fugue-hostd reads no pull request.
func withoutReader[Req, Res any](
	w *workItemHost, step string,
	call func(context.Context, *connect.Request[Req]) (*connect.Response[Res], error), msg *Req,
	clear func(*Res),
) *Res {
	h := w.h
	h.t.Helper()
	res, err := call(h.context(), connect.NewRequest(msg))
	h.bounded()
	if err != nil {
		h.record(step, refusal(h.t, err))
		return nil
	}
	said, ok := any(res.Msg).(readerAnswer)
	if !ok {
		h.t.Fatalf("%s: %T says nothing of pull requests", step, res.Msg)
	}
	state, hint := workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_UNSPECIFIED, ""
	if h.kind == probeGoHost {
		state, hint = workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_MISSING, ghHint
	}
	if said.GetPrReaderState() != state || said.GetPrReaderHint() != hint {
		h.t.Errorf("%s: the %s host says %v %q of pull requests", step, h.kind, said.GetPrReaderState(), said.GetPrReaderHint())
	}
	clear(res.Msg)
	h.record(step, answer(h.t, said))
	return res.Msg
}

func (w *workItemHost) list(step string, req *workitemsv1.ListWorkItemsRequest) {
	w.h.t.Helper()
	withoutReader(w, step, w.client.ListWorkItems, req, func(res *workitemsv1.ListWorkItemsResponse) {
		res.PrReaderState, res.PrReaderHint = 0, ""
	})
}

func (w *workItemHost) get(step, id string) *workitemsv1.GetWorkItemResponse {
	w.h.t.Helper()
	return withoutReader(w, step, w.client.GetWorkItem, &workitemsv1.GetWorkItemRequest{ItemId: id},
		func(res *workitemsv1.GetWorkItemResponse) { res.PrReaderState, res.PrReaderHint = 0, "" })
}

// create makes the item of the command "c1".
func (w *workItemHost) create(step, title string) string {
	w.h.t.Helper()
	res := contractCall(w.h, step, w.client.CreateLocalWorkItem,
		&workitemsv1.CreateLocalWorkItemRequest{CommandId: "c1", WorkspaceId: contractWorkspace, Title: title})
	return answered(w.h, res).GetItem().GetItemId()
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

func runWorkItemLife(h *contractHost) {
	w := h.workItems()
	h.unlock(w.conn)
	events := w.watch("empty topic")
	first := w.create("create", "Reconcile the ledger <b> & more")
	h.record("created event", events.next())
	w.create("replay", "Reconcile the ledger <b> & more")
	contractCall(h, "the command again for another item", w.client.CreateLocalWorkItem,
		&workitemsv1.CreateLocalWorkItemRequest{CommandId: "c1", WorkspaceId: contractWorkspace, Title: "Another title"})
	contractCall(h, "a second item", w.client.CreateLocalWorkItem, &workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "c2", WorkspaceId: contractWorkspace, Title: "Second", StatusCategory: inProgress,
	})
	h.record("second event", events.next())
	w.list("list", &workitemsv1.ListWorkItemsRequest{})
	w.list("list of a status", &workitemsv1.ListWorkItemsRequest{StatusCategory: inProgress})
	w.list("list of a workspace", &workitemsv1.ListWorkItemsRequest{WorkspaceId: "nowhere"})
	w.list("my list", &workitemsv1.ListWorkItemsRequest{View: workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_MINE})
	w.changes(events, first)
	w.watch("the topic anew")
	contractCall(h, "lock", w.vault().Lock, &vaultv1.LockRequest{})
	w.watch("the topic while locked")
	w.get("locked item", first)
	w.list("locked list", &workitemsv1.ListWorkItemsRequest{IncludeArchived: true})
	contractCall(h, "locked note", w.client.UpdateNote, &workitemsv1.UpdateNoteRequest{ItemId: first, ExpectedRevision: 1, Markdown: "x"})
	contractCall(h, "locked steps", w.client.UpdateSteps, &workitemsv1.UpdateStepsRequest{ItemId: first, ExpectedRevision: 3})
	contractCall(h, "locked replay", w.client.CreateLocalWorkItem, &workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "c1", WorkspaceId: contractWorkspace, Title: "Reconcile the ledger <b> & more",
	})
	contractCall(h, "refresh", w.client.RefreshWorkItems, &workitemsv1.RefreshWorkItemsRequest{})
}

// changes makes every change of one item, with a stale revision for each kind,
// and records the events.
func (w *workItemHost) changes(events *contractStream, id string) {
	h := w.h
	h.t.Helper()
	status := &workitemsv1.SetLocalStatusRequest{ItemId: id, ExpectedRevision: 1, StatusCategory: done}
	answered(h, contractCall(h, "status", w.client.SetLocalStatus, status))
	h.record("status event", events.next())
	contractCall(h, "stale status", w.client.SetLocalStatus, status)
	steps := &workitemsv1.UpdateStepsRequest{ItemId: id, ExpectedRevision: 2, Steps: []*workitemsv1.WorkItemStepInput{
		{Content: "first", Done: true}, {Content: "second"},
	}}
	answered(h, contractCall(h, "steps", w.client.UpdateSteps, steps))
	h.record("steps event", events.next())
	contractCall(h, "stale steps", w.client.UpdateSteps, steps)
	// A step under an id the item has not is a new one.
	answered(h, contractCall(h, "an unknown step", w.client.UpdateSteps, &workitemsv1.UpdateStepsRequest{
		ItemId: id, ExpectedRevision: 3, Steps: []*workitemsv1.WorkItemStepInput{{StepId: noSuchItem, Content: "x"}},
	}))
	h.record("unknown step event", events.next())
	note := &workitemsv1.UpdateNoteRequest{ItemId: id, Markdown: "# Note\n<&>"}
	answered(h, contractCall(h, "note", w.client.UpdateNote, note))
	h.record("note event", events.next())
	contractCall(h, "stale note", w.client.UpdateNote, note)
	w.get("the item", id)
	archive := &workitemsv1.ArchiveWorkItemRequest{ItemId: id, ExpectedRevision: 4}
	answered(h, contractCall(h, "archive", w.client.ArchiveWorkItem, archive))
	h.record("archive event", events.next())
	contractCall(h, "stale archive", w.client.ArchiveWorkItem, archive)
	w.list("list after archive", &workitemsv1.ListWorkItemsRequest{})
	w.list("list with archived", &workitemsv1.ListWorkItemsRequest{IncludeArchived: true})
	w.watch("topic with an archived item")
	restore := &workitemsv1.RestoreWorkItemRequest{ItemId: id, ExpectedRevision: 5}
	answered(h, contractCall(h, "restore", w.client.RestoreWorkItem, restore))
	h.record("restore event", events.next())
}

func runWorkItemLinks(h *contractHost) {
	w := h.workItems()
	h.unlock(w.conn)
	id := w.create("create", "Linked")
	events := w.watch("topic")
	link := linkStep(func(step string, req *workitemsv1.LinkWorkItemRequest) *workitemsv1.LinkWorkItemResponse {
		if req.TargetKind == 0 {
			req.TargetKind = toSession
		}
		if req.TargetRef == "" {
			req.TargetRef = "s-1"
		}
		return contractCall(h, step, w.client.LinkWorkItem, req)
	})
	link("link by id", &workitemsv1.LinkWorkItemRequest{ItemRef: byID(id)})
	h.record("linked event", events.next())
	// A link that changes nothing makes no event: the next one read is the next change.
	link("link again", &workitemsv1.LinkWorkItemRequest{ItemRef: byID(id)})
	link("link by local key", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey(" WI-1 "), TargetRef: "s-2"})
	h.record("linked by key event", events.next())
	refusedLinks(link, id)
	jira := answered(h, link("link by url", &workitemsv1.LinkWorkItemRequest{
		ItemRef: byURL("https://acme.atlassian.net/browse/ACME-7"), WorkspaceId: contractWorkspace,
	})).GetLink().GetItemId()
	h.record("jira created event", events.next())
	h.record("jira linked event", events.next())
	link("link by jira key", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey("ACME-7"), TargetRef: "s-3"})
	h.record("jira linked again event", events.next())
	link("link by a new jira key", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey("ACME-8"), WorkspaceId: contractWorkspace})
	h.record("second jira created event", events.next())
	h.record("second jira linked event", events.next())
	w.get("jira item", jira)
	dismiss := &workitemsv1.DismissLinkRequest{ItemId: id, TargetKind: toSession, TargetRef: "s-1"}
	contractCall(h, "dismiss", w.client.DismissLink, dismiss)
	h.record("dismissed event", events.next())
	w.roots(events, id)
	w.get("the item", id)
}

func byID(value string) *workitemsv1.LinkWorkItemRequest_ItemId {
	return &workitemsv1.LinkWorkItemRequest_ItemId{ItemId: value}
}

func byKey(value string) *workitemsv1.LinkWorkItemRequest_Key {
	return &workitemsv1.LinkWorkItemRequest_Key{Key: value}
}

func byURL(value string) *workitemsv1.LinkWorkItemRequest_Url {
	return &workitemsv1.LinkWorkItemRequest_Url{Url: value}
}

// linkStep makes one call of LinkWorkItem, of the session s-1 unless it says
// otherwise.
type linkStep func(step string, req *workitemsv1.LinkWorkItemRequest) *workitemsv1.LinkWorkItemResponse

// refusedLinks makes the links a host must refuse; id is an item that is there.
func refusedLinks(link linkStep, id string) {
	link("link of nothing", &workitemsv1.LinkWorkItemRequest{})
	link("link of an empty id", &workitemsv1.LinkWorkItemRequest{ItemRef: byID("")})
	link("link of an unknown id", &workitemsv1.LinkWorkItemRequest{ItemRef: byID(noSuchItem)})
	link("link of an unknown kind", &workitemsv1.LinkWorkItemRequest{ItemRef: byID(id), TargetKind: 9})
	link("link of a bad key", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey("not a key")})
	link("link of a bad url", &workitemsv1.LinkWorkItemRequest{ItemRef: byURL("https://acme.atlassian.net/x"), WorkspaceId: contractWorkspace})
	link("link by url without a workspace", &workitemsv1.LinkWorkItemRequest{ItemRef: byURL("https://acme.atlassian.net/browse/ACME-1")})
	link("link of another site", &workitemsv1.LinkWorkItemRequest{
		ItemRef: byURL("https://other.atlassian.net/browse/ACME-1"), WorkspaceId: contractWorkspace,
	})
	link("link of an unknown project", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey("NOPE-1"), WorkspaceId: contractWorkspace})
	link("link by key without a workspace", &workitemsv1.LinkWorkItemRequest{ItemRef: byKey("ACME-1")})
}

// roots sets the roots of an item, adding one to the workspace.
func (w *workItemHost) roots(events *contractStream, id string) {
	h := w.h
	h.t.Helper()
	set := func(step string, revision uint64, roots ...*workitemsv1.WorkItemRootInput) {
		contractCall(h, step, w.client.SetWorkItemRoots,
			&workitemsv1.SetWorkItemRootsRequest{ItemId: id, ExpectedRevision: revision, Roots: roots})
	}
	root := func(name, path, access string) *workitemsv1.WorkItemRootInput {
		return &workitemsv1.WorkItemRootInput{RootName: name, Path: path, Access: access}
	}
	set("roots of a stale revision", 9, root("docs", sharedRoot, "ro"))
	set("a root without a name", 1, root(" ", sharedRoot, "ro"))
	set("a root twice", 1, root("docs", sharedRoot, "ro"), root("docs ", sharedRoot, "ro"))
	set("a missing root without a path", 1, root("docs", "", "ro"))
	set("a relative root", 1, root("docs", "share", "ro"))
	set("a root of another access", 1, root("docs", sharedRoot, "admin"))
	set("a root that is not there", 1, root("docs", "/nonexistent/fugue", "ro"))
	set("roots", 1, root("docs", sharedRoot, "ro"))
	h.record("roots event", events.next())
	set("roots the workspace has", 2, root("docs", "", ""))
	h.record("roots again event", events.next())
	set("no roots", 3)
	h.record("no roots event", events.next())
}

func runWorkItemPlans(h *contractHost) {
	w := h.workItems()
	h.unlock(w.conn)
	id := w.create("create", "Planned")
	link := func(step, session string) {
		answered(h, contractCall(h, step, w.client.LinkWorkItem, &workitemsv1.LinkWorkItemRequest{
			ItemRef: &workitemsv1.LinkWorkItemRequest_ItemId{ItemId: id}, TargetKind: toSession, TargetRef: session,
		}))
	}
	link("link the planner", planSession)
	link("link a session nobody has", "nobody")
	// The Go host reads the stored secrets after it answered the unlock.
	testutil.Poll(h.t, "the stored secret to be masked", func() bool {
		h.bounded()
		res, err := w.client.GetWorkItem(h.context(), connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: id}))
		if err != nil || len(res.Msg.GetItem().GetSessionPlans()) != 1 {
			return false
		}
		return !strings.Contains(res.Msg.GetItem().GetSessionPlans()[0].GetSteps()[1].GetText(), planSecret)
	})
	got := w.get("item with a plan", id)
	if len(got.GetItem().GetSessionPlans()) != 1 {
		h.t.Fatalf("the %s host shows no plan", h.kind)
	}
	contractCall(h, "dismiss", w.client.DismissLink,
		&workitemsv1.DismissLinkRequest{ItemId: id, TargetKind: toSession, TargetRef: planSession})
	w.get("item after the dismissal", id)
	link("link the planner again", planSession)
	w.get("item with the plan again", id)
	contractCall(h, "lock", w.vault().Lock, &vaultv1.LockRequest{})
	w.get("locked item", id)
}

// seedWorkItemSnapshot adds a Jira item with a snapshot of a tracker, as the Go
// host stores it from a tool's output.
func seedWorkItemSnapshot(t *testing.T, dataDir string) {
	t.Helper()
	seedWorkItems(t, dataDir)
	db := openGoStore(t, dataDir)
	defer closeGoStore(t, db)
	store, err := workitems.NewStore(db.DB(), unlockedGo(t, db), secretsClock(), ids.NewSequence("jira-"), nil, nil)
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}
	item, _, err := store.GetOrCreateJiraItem(t.Context(), contractWorkspace, "acme.atlassian.net", "ACME-7")
	if err != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", err)
	}
	snapshot := &workitems.Snapshot{
		Source: workitems.SourceTranscript, StatusName: "In Review <x>", StatusCategory: workitems.StatusInProgress,
		FetchedAt: secretsClock().Now(), Title: "Snapshot title", Assignee: "someone",
		Fields: map[string]string{"priority": "High", "sprint": "12"},
	}
	if err := store.UpsertSnapshot(t.Context(), item.ItemID, snapshot); err != nil {
		t.Fatalf("UpsertSnapshot: %v", err)
	}
}

// runWorkItemSnapshot reads the stored snapshot with the vault locked, unlocked
// and locked again.
func runWorkItemSnapshot(h *contractHost) {
	w := h.workItems()
	show := func(step string) {
		w.list(step+" list", &workitemsv1.ListWorkItemsRequest{})
		w.watch(step + " topic")
	}
	show("locked first")
	h.unlock(w.conn)
	listed, err := w.client.ListWorkItems(h.context(), connect.NewRequest(&workitemsv1.ListWorkItemsRequest{}))
	if err != nil || len(listed.Msg.GetItems()) != 1 || listed.Msg.GetItems()[0].GetSnapshot().GetTitle() == "" {
		h.t.Fatalf("no snapshot: %v", err)
	}
	id := listed.Msg.GetItems()[0].GetItemId()
	show("unlocked")
	w.get("unlocked item", id)
	contractCall(h, "lock", w.vault().Lock, &vaultv1.LockRequest{})
	show("locked again")
	w.get("locked item", id)
}
