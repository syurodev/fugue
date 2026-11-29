package hostapi

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
)

const (
	testWorkitemsGuardPrincipal = "guard"
	testWorkitemsCmdLocal1      = "cmd-local-1"
	testWorkitemsBlockedText    = "blocked"
)

func newWorkitemsRPCClient(t *testing.T, v *vendorHost) (workitemsv1connect.WorkItemServiceClient, hostv1connect.HostServiceClient, vaultv1connect.VaultServiceClient) {
	t.Helper()
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello: %v", err)
	}
	return workitemsv1connect.NewWorkItemServiceClient(hc, testBaseURL),
		host,
		vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
}

func writeFugueHomeConfig(t *testing.T, fugueHome, rawTOML string) {
	t.Helper()
	if err := os.MkdirAll(fugueHome, 0o700); err != nil {
		t.Fatalf("mkdir fugueHome: %v", err)
	}
	if err := os.WriteFile(filepath.Join(fugueHome, "config.toml"), []byte(rawTOML), 0o600); err != nil {
		t.Fatalf("write config.toml: %v", err)
	}
}

func assertWorkitemsRPCsDenied(t *testing.T, c workitemsv1connect.WorkItemServiceClient) {
	t.Helper()
	ctx := t.Context()
	if _, err := c.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{})); err == nil {
		t.Fatal("ListWorkItems allowed unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
	if _, err := c.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "c1", WorkspaceId: "w1", Title: "x",
	})); err == nil {
		t.Fatal("CreateLocalWorkItem allowed unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
}

func TestWorkitemsPrincipalRefusals(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")

	t.Run("unhelloed", func(t *testing.T) {
		t.Parallel()
		_, hc := newTestClient(t, v.sockPath)
		assertWorkitemsRPCsDenied(t, workitemsv1connect.NewWorkItemServiceClient(hc, testBaseURL))
	})
	t.Run("session", func(t *testing.T) {
		t.Parallel()
		wsID := v.workspaceWithRoot(t, t.TempDir())
		_ = v.readySession(t, "wi-deny-sess-1", wsID, "")
		tokens := sessionTokens(t, 1)
		_, sessHTTP, err := attachSession(t, v.sockPath, tokens[0])
		if err != nil {
			t.Fatal(err)
		}
		assertWorkitemsRPCsDenied(t, workitemsv1connect.NewWorkItemServiceClient(sessHTTP, testBaseURL))
	})
	t.Run("guard", func(t *testing.T) {
		t.Parallel()
		svc, err := v.hp.Runtime().WorkitemsService()
		if err != nil {
			t.Fatalf("WorkitemsService: %v", err)
		}
		if _, lErr := svc.ListWorkItems(t.Context(), testWorkitemsGuardPrincipal, &app.WorkItemListFilter{}); errcode.CodeOf(lErr) != errcode.PermissionDenied {
			t.Fatalf("guard ListWorkItems = %v, want permission_denied", lErr)
		}
		if _, cErr := svc.CreateLocalWorkItem(t.Context(), &app.CreateLocalWorkItemCommand{
			Principal: testWorkitemsGuardPrincipal, CommandID: "c1", WorkspaceID: "w1", Title: "x",
		}); errcode.CodeOf(cErr) != errcode.PermissionDenied {
			t.Fatalf("guard CreateLocalWorkItem = %v, want permission_denied", cErr)
		}
	})
}

func TestWorkitemsCommandIDReplayAndMismatch(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	writeFugueHomeConfig(t, v.fugueHome, "[tasks]\nkey_prefix = \"PAY\"\n")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	first, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   testWorkitemsCmdLocal1,
		WorkspaceId: wsID,
		Title:       "First task",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	if first.Msg.GetItem().GetKey() != "PAY-1" {
		t.Fatalf("board key = %q, want PAY-1", first.Msg.GetItem().GetKey())
	}

	replay, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   testWorkitemsCmdLocal1,
		WorkspaceId: wsID,
		Title:       "First task",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem replay: %v", err)
	}
	if replay.Msg.GetItem().GetItemId() != first.Msg.GetItem().GetItemId() || replay.Msg.GetItem().GetKey() != "PAY-1" {
		t.Fatalf("replay mismatch: got (%q, %q), want (%q, PAY-1)",
			replay.Msg.GetItem().GetItemId(), replay.Msg.GetItem().GetKey(), first.Msg.GetItem().GetItemId())
	}

	_, mismatchErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId:   testWorkitemsCmdLocal1,
		WorkspaceId: wsID,
		Title:       "Different task",
	}))
	assertConnectCode(t, mismatchErr, connect.CodeInvalidArgument, errcode.InvalidArgument)
}

func TestWorkitemsTHE04SetWorkItemRoots(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	created, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-roots-1", WorkspaceId: wsID, Title: "Roots item",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	item := created.Msg.GetItem()

	_, missingErr := wiClient.SetWorkItemRoots(ctx, connect.NewRequest(&workitemsv1.SetWorkItemRootsRequest{
		ItemId: item.GetItemId(), ExpectedRevision: item.GetRevision(),
		Roots: []*workitemsv1.WorkItemRootInput{{RootName: "missing-no-path"}},
	}))
	assertConnectCode(t, missingErr, connect.CodeFailedPrecondition, errcode.WorkitemsRootNotInWorkspace)

	revBefore := workspaceConfigRev(t, v, wsID)
	updated, err := wiClient.SetWorkItemRoots(ctx, connect.NewRequest(&workitemsv1.SetWorkItemRootsRequest{
		ItemId: item.GetItemId(), ExpectedRevision: item.GetRevision(),
		Roots: []*workitemsv1.WorkItemRootInput{
			{RootName: "main"},
			{RootName: "api", Path: t.TempDir(), Access: "rw"},
		},
	}))
	if err != nil || len(updated.Msg.GetItem().GetRoots()) != 2 {
		t.Fatalf("SetWorkItemRoots(add-root) = (%+v, %v)", updated, err)
	}
	if revAfter := workspaceConfigRev(t, v, wsID); revAfter <= revBefore {
		t.Fatalf("config_revision did not increase: before=%d after=%d", revBefore, revAfter)
	}

	assertSetWorkItemRootsPartwayFailure(t, v, wiClient, wsID, updated.Msg.GetItem())
}

func workspaceConfigRev(t *testing.T, v *vendorHost, wsID string) int64 {
	t.Helper()
	ws, err := v.workspaces.GetWorkspace(t.Context(), connect.NewRequest(&workspacev1.GetWorkspaceRequest{Id: wsID}))
	if err != nil {
		t.Fatalf("GetWorkspace: %v", err)
	}
	return ws.Msg.GetWorkspace().GetConfigRevision()
}

func assertSetWorkItemRootsPartwayFailure(
	t *testing.T,
	v *vendorHost,
	wiClient workitemsv1connect.WorkItemServiceClient,
	wsID string,
	item *workitemsv1.WorkItem,
) {
	t.Helper()
	ctx := t.Context()
	badExtra := filepath.Join(t.TempDir(), "does-not-exist")
	_, partErr := wiClient.SetWorkItemRoots(ctx, connect.NewRequest(&workitemsv1.SetWorkItemRootsRequest{
		ItemId: item.GetItemId(), ExpectedRevision: item.GetRevision(),
		Roots: []*workitemsv1.WorkItemRootInput{
			{RootName: "main"},
			{RootName: "good-extra", Path: t.TempDir(), Access: "rw"},
			{RootName: "bad-extra", Path: badExtra, Access: "rw"},
		},
	}))
	if partErr == nil || !strings.Contains(partErr.Error(), "bad-extra") {
		t.Fatalf("partway error = %v, want error naming bad-extra", partErr)
	}

	ws, err := v.workspaces.GetWorkspace(ctx, connect.NewRequest(&workspacev1.GetWorkspaceRequest{Id: wsID}))
	if err != nil {
		t.Fatalf("GetWorkspace partway: %v", err)
	}
	if !hasWorkspaceRoot(ws.Msg.GetWorkspace().GetRoots(), "good-extra") {
		t.Fatal("expected good-extra to remain in workspace after partway failure")
	}

	gotItem, err := wiClient.GetWorkItem(ctx, connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: item.GetItemId()}))
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if len(gotItem.Msg.GetItem().GetRoots()) != 2 {
		t.Fatalf("item roots changed after partway failure: got %v, want 2", gotItem.Msg.GetItem().GetRoots())
	}
}

func hasWorkspaceRoot(roots []*workspacev1.Root, name string) bool {
	for _, r := range roots {
		if r.GetName() == name {
			return true
		}
	}
	return false
}

func TestWorkitemsTHE05VaultLockedAndTopic(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, hostClient, vc := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	const (
		secretTitle = "SENSITIVE_TITLE_TEXT_123"
		secretStep  = "SENSITIVE_STEP_TEXT_456"
		secretNote  = "SENSITIVE_NOTE_TEXT_789"
	)

	itemID := runUnlockedTopicChecks(t, ctx, wsID, wiClient, hostClient, secretTitle, secretStep, secretNote)

	if _, lockErr := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); lockErr != nil {
		t.Fatalf("Lock: %v", lockErr)
	}
	assertLockedReadsAndWritesFailClosed(t, ctx, wsID, itemID, wiClient)
	assertLockedTopicMetadataOnly(t, ctx, itemID, wiClient, hostClient, secretTitle, secretStep, secretNote)
}

func runUnlockedTopicChecks(
	t *testing.T,
	ctx context.Context,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
	hostClient hostv1connect.HostServiceClient,
	secretTitle, secretStep, secretNote string,
) string {
	t.Helper()
	subCtx, subCancel := context.WithTimeout(ctx, 5*time.Second)
	defer subCancel()
	stream, err := hostClient.Subscribe(subCtx, connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicWorkitems}))
	if err != nil {
		t.Fatalf("Subscribe(unlocked): %v", err)
	}
	defer func() {
		if cErr := stream.Close(); cErr != nil {
			t.Errorf("close unlocked stream: %v", cErr)
		}
	}()
	if !stream.Receive() || stream.Msg().GetSnapshot() == nil {
		t.Fatalf("expected initial snapshot, err=%v", stream.Err())
	}

	created, cErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-e05", WorkspaceId: wsID, Title: secretTitle,
	}))
	if cErr != nil {
		t.Fatalf("CreateLocalWorkItem: %v", cErr)
	}
	item := created.Msg.GetItem()
	if _, sErr := wiClient.UpdateSteps(ctx, connect.NewRequest(&workitemsv1.UpdateStepsRequest{
		ItemId: item.GetItemId(), ExpectedRevision: item.GetRevision(),
		Steps: []*workitemsv1.WorkItemStepInput{{Content: secretStep}},
	})); sErr != nil {
		t.Fatalf("UpdateSteps: %v", sErr)
	}
	if _, nErr := wiClient.UpdateNote(ctx, connect.NewRequest(&workitemsv1.UpdateNoteRequest{
		ItemId: item.GetItemId(), ExpectedRevision: 0, Markdown: secretNote,
	})); nErr != nil {
		t.Fatalf("UpdateNote: %v", nErr)
	}

	for i := range 3 {
		if !stream.Receive() || stream.Msg().GetEvent() == nil {
			t.Fatalf("expected event %d while unlocked, err=%v", i, stream.Err())
		}
		assertNoSealedBytes(t, stream.Msg().GetEvent().GetPayload(), secretTitle, secretStep, secretNote)
	}
	return item.GetItemId()
}

func assertLockedReadsAndWritesFailClosed(
	t *testing.T,
	ctx context.Context,
	wsID, itemID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
) {
	t.Helper()
	listResp, lErr := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{WorkspaceId: wsID}))
	if lErr != nil {
		t.Fatalf("ListWorkItems(locked): %v", lErr)
	}
	if len(listResp.Msg.GetItems()) != 1 || !listResp.Msg.GetItems()[0].GetVaultLocked() || listResp.Msg.GetItems()[0].GetTitle() != "" {
		t.Fatalf("ListWorkItems(locked) leaked or missing metadata: %+v", listResp.Msg.GetItems())
	}
	getResp, gErr := wiClient.GetWorkItem(ctx, connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: itemID}))
	if gErr != nil {
		t.Fatalf("GetWorkItem(locked): %v", gErr)
	}
	if !getResp.Msg.GetItem().GetVaultLocked() || getResp.Msg.GetItem().GetTitle() != "" ||
		len(getResp.Msg.GetItem().GetSteps()) != 0 || getResp.Msg.GetItem().GetNote() != nil {
		t.Fatal("GetWorkItem(locked) returned sealed fields")
	}

	_, createErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-locked", WorkspaceId: wsID, Title: testWorkitemsBlockedText,
	}))
	assertConnectCode(t, createErr, connect.CodeFailedPrecondition, errcode.FailedPrecondition)

	_, stepsErr := wiClient.UpdateSteps(ctx, connect.NewRequest(&workitemsv1.UpdateStepsRequest{
		ItemId: itemID, ExpectedRevision: 2,
		Steps: []*workitemsv1.WorkItemStepInput{{Content: testWorkitemsBlockedText}},
	}))
	assertConnectCode(t, stepsErr, connect.CodeFailedPrecondition, errcode.FailedPrecondition)

	_, noteErr := wiClient.UpdateNote(ctx, connect.NewRequest(&workitemsv1.UpdateNoteRequest{
		ItemId: itemID, ExpectedRevision: 1, Markdown: testWorkitemsBlockedText,
	}))
	assertConnectCode(t, noteErr, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
}

func assertLockedTopicMetadataOnly(
	t *testing.T,
	ctx context.Context,
	itemID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
	hostClient hostv1connect.HostServiceClient,
	secretTitle, secretStep, secretNote string,
) {
	t.Helper()
	lockedCtx, lockedCancel := context.WithTimeout(ctx, 5*time.Second)
	defer lockedCancel()
	stream, err := hostClient.Subscribe(lockedCtx, connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicWorkitems}))
	if err != nil {
		t.Fatalf("Subscribe(locked): %v", err)
	}
	defer func() {
		if cErr := stream.Close(); cErr != nil {
			t.Errorf("close locked stream: %v", cErr)
		}
	}()
	if !stream.Receive() || stream.Msg().GetSnapshot() == nil {
		t.Fatalf("expected locked snapshot, err=%v", stream.Err())
	}
	snapState := stream.Msg().GetSnapshot().GetState()
	assertNoSealedBytes(t, snapState, secretTitle, secretStep, secretNote)
	var snapObj struct {
		VaultLocked bool `json:"vault_locked"`
	}
	if uErr := json.Unmarshal(snapState, &snapObj); uErr != nil || !snapObj.VaultLocked {
		t.Fatalf("locked snapshot vault_locked = %v (err=%v), want true", snapObj.VaultLocked, uErr)
	}

	if _, aErr := wiClient.ArchiveWorkItem(ctx, connect.NewRequest(&workitemsv1.ArchiveWorkItemRequest{
		ItemId: itemID, ExpectedRevision: 2,
	})); aErr != nil {
		t.Fatalf("ArchiveWorkItem(locked): %v", aErr)
	}
	if !stream.Receive() || stream.Msg().GetEvent() == nil {
		t.Fatalf("expected locked event, err=%v", stream.Err())
	}
	assertNoSealedBytes(t, stream.Msg().GetEvent().GetPayload(), secretTitle, secretStep, secretNote)
}

func assertNoSealedBytes(t *testing.T, payload []byte, needles ...string) {
	t.Helper()
	for _, n := range needles {
		if bytes.Contains(payload, []byte(n)) {
			t.Fatal("sealed content leaked in workitems topic payload")
		}
	}
}

func TestWorkitemsLinkResolution(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	writeFugueHomeConfig(t, v.fugueHome, "[tasks]\nkey_prefix = \"PAY\"\n[workitems.jira]\nsites = [\"acme.atlassian.net\"]\nprojects = [\"ENG\"]\n")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	localResp, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-link-local", WorkspaceId: wsID, Title: "Local link",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	assertLocalAndURLLinkCases(t, ctx, wsID, wiClient, localResp.Msg.GetItem())
	assertKeyLinkResolutionCases(t, ctx, v, wsID, wiClient)
}

func assertLocalAndURLLinkCases(
	t *testing.T,
	ctx context.Context,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
	localItem *workitemsv1.WorkItem,
) {
	t.Helper()
	if _, err := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		ItemRef:    &workitemsv1.LinkWorkItemRequest_ItemId{ItemId: localItem.GetItemId()},
		TargetKind: workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:  "sess-id",
	})); err != nil {
		t.Fatalf("LinkWorkItem(item_id): %v", err)
	}
	lnk, err := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: localItem.GetKey()},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_BRANCH,
		TargetRef:   "feat/pay-1",
	}))
	if err != nil || lnk.Msg.GetLink().GetSource() != workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL {
		t.Fatalf("LinkWorkItem(local key) = (%+v, %v)", lnk, err)
	}
	urlLnk, err := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Url{Url: "https://acme.atlassian.net/browse/ENG-10"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR,
		TargetRef:   "pr#10",
	}))
	if err != nil || urlLnk.Msg.GetLink().GetState() != workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED {
		t.Fatalf("LinkWorkItem(url) = (%+v, %v)", urlLnk, err)
	}
	dis, err := wiClient.DismissLink(ctx, connect.NewRequest(&workitemsv1.DismissLinkRequest{
		ItemId:     urlLnk.Msg.GetLink().GetItemId(),
		TargetKind: workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_PR,
		TargetRef:  "pr#10",
	}))
	if err != nil || dis.Msg.GetLink().GetState() != workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_DISMISSED {
		t.Fatalf("DismissLink = (%+v, %v)", dis, err)
	}
	_, badSiteErr := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Url{Url: "https://other.atlassian.net/browse/ENG-11"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:   "sess-bad",
	}))
	assertConnectCode(t, badSiteErr, connect.CodeInvalidArgument, errcode.WorkitemsInvalidKey)
}

func assertKeyLinkResolutionCases(
	t *testing.T,
	ctx context.Context,
	v *vendorHost,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
) {
	t.Helper()
	_, unkErr := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: "UNK-99"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:   "sess-unk",
	}))
	assertConnectCode(t, unkErr, connect.CodeInvalidArgument, errcode.WorkitemsInvalidKey)

	if _, err := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: "ENG-12"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_TEAM,
		TargetRef:   "team-1",
	})); err != nil {
		t.Fatalf("LinkWorkItem(known project single site): %v", err)
	}

	writeFugueHomeConfig(t, v.fugueHome, "[workitems.jira]\nsites = [\"acme.atlassian.net\", \"beta.atlassian.net\"]\nprojects = [\"ENG\"]\n")
	_, multiErr := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: "ENG-13"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:   "sess-multi",
	}))
	assertConnectCode(t, multiErr, connect.CodeInvalidArgument, errcode.WorkitemsInvalidKey)

	wiStore, err := v.hp.Runtime().WorkitemsStore()
	if err != nil {
		t.Fatalf("WorkitemsStore: %v", err)
	}
	if _, _, err := wiStore.GetOrCreateJiraItem(ctx, wsID, "acme.atlassian.net", "ENG-50"); err != nil {
		t.Fatalf("seed acme ENG-50: %v", err)
	}
	if _, _, err := wiStore.GetOrCreateJiraItem(ctx, wsID, "beta.atlassian.net", "ENG-50"); err != nil {
		t.Fatalf("seed beta ENG-50: %v", err)
	}
	_, ambErr := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: "ENG-50"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:   "sess-amb",
	}))
	assertConnectCode(t, ambErr, connect.CodeInvalidArgument, errcode.WorkitemsInvalidKey)
}

func TestWorkitemsPublicErrorCodes(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	_, err := wiClient.GetWorkItem(ctx, connect.NewRequest(&workitemsv1.GetWorkItemRequest{ItemId: "missing-id"}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.WorkitemsNotFound)

	created, err := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-codes-1", WorkspaceId: wsID, Title: "Codes item",
	}))
	if err != nil {
		t.Fatalf("CreateLocalWorkItem: %v", err)
	}
	_, revErr := wiClient.UpdateSteps(ctx, connect.NewRequest(&workitemsv1.UpdateStepsRequest{
		ItemId: created.Msg.GetItem().GetItemId(), ExpectedRevision: 99,
		Steps: []*workitemsv1.WorkItemStepInput{{Content: "stale"}},
	}))
	assertConnectCode(t, revErr, connect.CodeFailedPrecondition, errcode.WorkitemsRevisionConflict)

	_, keyErr := wiClient.LinkWorkItem(ctx, connect.NewRequest(&workitemsv1.LinkWorkItemRequest{
		WorkspaceId: wsID,
		ItemRef:     &workitemsv1.LinkWorkItemRequest_Key{Key: "bad-key"},
		TargetKind:  workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
		TargetRef:   "sess-1",
	}))
	assertConnectCode(t, keyErr, connect.CodeInvalidArgument, errcode.WorkitemsInvalidKey)

	_, rootErr := wiClient.SetWorkItemRoots(ctx, connect.NewRequest(&workitemsv1.SetWorkItemRootsRequest{
		ItemId: created.Msg.GetItem().GetItemId(), ExpectedRevision: created.Msg.GetItem().GetRevision(),
		Roots: []*workitemsv1.WorkItemRootInput{{RootName: "absent"}},
	}))
	assertConnectCode(t, rootErr, connect.CodeFailedPrecondition, errcode.WorkitemsRootNotInWorkspace)

	writeFugueHomeConfig(t, v.fugueHome, "[workitems.jira]\nsites = [\"https://not-a-bare-host.example\"]\n")
	_, cfgErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-codes-cfg", WorkspaceId: wsID, Title: "Invalid cfg",
	}))
	assertConnectCode(t, cfgErr, connect.CodeInvalidArgument, errcode.WorkitemsConfigInvalid)
}

func TestWorkitemsListFiltersViewAndCursor(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	wiClient, _, _ := newWorkitemsRPCClient(t, v)
	ctx := t.Context()

	seedListTestItems(t, ctx, v, wsID, wiClient)

	mine, err := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{
		WorkspaceId: wsID, View: workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_MINE,
	}))
	if err != nil || len(mine.Msg.GetItems()) != 2 {
		t.Fatalf("ListWorkItems(mine) = (%d items, %v), want 2", len(mine.Msg.GetItems()), err)
	}

	p1, err := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{
		WorkspaceId: wsID, View: workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_ALL, Limit: 2,
	}))
	if err != nil || len(p1.Msg.GetItems()) != 2 || p1.Msg.GetNextCursor() == "" {
		t.Fatalf("page 1 = (%d items, cursor=%q, err=%v)", len(p1.Msg.GetItems()), p1.Msg.GetNextCursor(), err)
	}
	p2, err := wiClient.ListWorkItems(ctx, connect.NewRequest(&workitemsv1.ListWorkItemsRequest{
		WorkspaceId: wsID, View: workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_ALL,
		Cursor: p1.Msg.GetNextCursor(), Limit: 2,
	}))
	if err != nil || len(p2.Msg.GetItems()) != 1 || p2.Msg.GetNextCursor() != "" {
		t.Fatalf("page 2 = (%d items, cursor=%q, err=%v)", len(p2.Msg.GetItems()), p2.Msg.GetNextCursor(), err)
	}
}

func seedListTestItems(
	t *testing.T,
	ctx context.Context,
	v *vendorHost,
	wsID string,
	wiClient workitemsv1connect.WorkItemServiceClient,
) {
	t.Helper()
	wiStore, err := v.hp.Runtime().WorkitemsStore()
	if err != nil {
		t.Fatalf("WorkitemsStore: %v", err)
	}
	if _, cErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-list-1", WorkspaceId: wsID, Title: "L1",
	})); cErr != nil {
		t.Fatalf("CreateLocalWorkItem 1: %v", cErr)
	}
	if _, cErr := wiClient.CreateLocalWorkItem(ctx, connect.NewRequest(&workitemsv1.CreateLocalWorkItemRequest{
		CommandId: "cmd-list-2", WorkspaceId: wsID, Title: "L2",
	})); cErr != nil {
		t.Fatalf("CreateLocalWorkItem 2: %v", cErr)
	}
	jiraItem, _, jErr := wiStore.GetOrCreateJiraItem(ctx, wsID, "acme.atlassian.net", "ENG-1")
	if jErr != nil {
		t.Fatalf("GetOrCreateJiraItem: %v", jErr)
	}
	if _, lErr := wiStore.LinkItem(ctx, &app.WorkItemLinkInput{
		ItemID: jiraItem.ItemID, TargetKind: app.WorkItemTargetSession, TargetRef: "s1",
		Source: app.WorkItemLinkSourceMention, State: app.WorkItemLinkStateSuggested,
	}); lErr != nil {
		t.Fatalf("LinkItem suggested: %v", lErr)
	}
}
