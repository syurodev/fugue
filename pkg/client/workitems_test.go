package client_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

const (
	testWorkItemID    = "wi-1"
	testWorkItemKey   = "PAY-1"
	testWorkItemTitle = "Ship host API"
	testWorkItemLink  = "lnk-1"
	testWorkItemRef   = "sess-1"
	testWorkItemSock  = "workitems.sock"
)

var errTestWorkItemConflict = errors.New("conflict")

type fakeWorkItemService struct {
	hostv1connect.UnimplementedHostServiceHandler
	listReq    *workitemsv1.ListWorkItemsRequest
	getReq     *workitemsv1.GetWorkItemRequest
	createReq  *workitemsv1.CreateLocalWorkItemRequest
	linkReq    *workitemsv1.LinkWorkItemRequest
	dismissReq *workitemsv1.DismissLinkRequest
	rootsReq   *workitemsv1.SetWorkItemRootsRequest
	stepsReq   *workitemsv1.UpdateStepsRequest
	noteReq    *workitemsv1.UpdateNoteRequest
	statusReq  *workitemsv1.SetLocalStatusRequest
	archiveReq *workitemsv1.ArchiveWorkItemRequest
	restoreReq *workitemsv1.RestoreWorkItemRequest
	refreshReq *workitemsv1.RefreshWorkItemsRequest
	writeErr   error
}

func (f *fakeWorkItemService) Hello(_ context.Context, _ *connect.Request[hostv1.HelloRequest]) (*connect.Response[hostv1.HelloResponse], error) {
	return connect.NewResponse(&hostv1.HelloResponse{HostVersion: "v1", ApiVersion: "v1"}), nil
}

func (f *fakeWorkItemService) Subscribe(_ context.Context, req *connect.Request[hostv1.SubscribeRequest], stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	if req.Msg.GetTopic() != client.TopicWorkitems {
		return connect.NewError(connect.CodeNotFound, errTestWorkItemConflict)
	}
	now := time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC)
	snapState, err := json.Marshal(client.WorkItemsSnapshot{
		VaultLocked: false,
		Items: []client.WorkItemsSnapshotItem{{
			ItemID:         testWorkItemID,
			Kind:           client.WorkItemKindLocal,
			Key:            testWorkItemKey,
			WorkspaceID:    testWorkspaceID,
			StatusCategory: client.WorkItemStatusTodo,
			UpdatedAt:      now,
			Title:          testWorkItemTitle,
		}},
	})
	if err != nil {
		return fmt.Errorf("marshal workitems snapshot: %w", err)
	}
	if sErr := stream.Send(&hostv1.SubscribeResponse{
		Kind: &hostv1.SubscribeResponse_Snapshot{Snapshot: &hostv1.SnapshotEvent{
			Sequence: 1, IncarnationId: "inc-wi-1", State: snapState,
		}},
	}); sErr != nil {
		return fmt.Errorf("send workitems snapshot: %w", sErr)
	}
	evPayload, err := json.Marshal(client.WorkItemsEvent{
		ItemID:      testWorkItemID,
		WorkspaceID: testWorkspaceID,
		Kind:        client.WorkItemEventCreated,
		At:          now,
	})
	if err != nil {
		return fmt.Errorf("marshal workitems event: %w", err)
	}
	if sErr := stream.Send(&hostv1.SubscribeResponse{
		Kind: &hostv1.SubscribeResponse_Event{Event: &hostv1.HostEvent{
			Sequence: 2, Type: client.WorkItemEventCreated, Payload: evPayload,
		}},
	}); sErr != nil {
		return fmt.Errorf("send workitems event: %w", sErr)
	}
	if eErr := stream.Send(&hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{End: &hostv1.StreamEnd{}}}); eErr != nil {
		return fmt.Errorf("send workitems end: %w", eErr)
	}
	return nil
}

func sampleProtoWorkItem(rev uint64, status workitemsv1.WorkItemStatusCategory, archived bool) *workitemsv1.WorkItem {
	now := timestamppb.New(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))
	var archivedAt *timestamppb.Timestamp
	if archived {
		archivedAt = now
	}
	return &workitemsv1.WorkItem{
		ItemId:         testWorkItemID,
		Kind:           workitemsv1.WorkItemKind_WORK_ITEM_KIND_LOCAL,
		BoardKey:       testWorkItemKey,
		Key:            testWorkItemKey,
		WorkspaceId:    testWorkspaceID,
		StatusCategory: status,
		ArchivedAt:     archivedAt,
		Revision:       rev,
		CreatedAt:      now,
		UpdatedAt:      now,
		Title:          testWorkItemTitle,
		Roots:          []string{testRoot},
		Links: []*workitemsv1.WorkItemLink{{
			LinkId:     testWorkItemLink,
			ItemId:     testWorkItemID,
			TargetKind: workitemsv1.WorkItemLinkTargetKind_WORK_ITEM_LINK_TARGET_KIND_SESSION,
			TargetRef:  testWorkItemRef,
			Source:     workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL,
			State:      workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED,
			FirstAt:    now,
			LastAt:     now,
		}},
		Steps: []*workitemsv1.WorkItemStep{{
			StepId:   "st-1",
			Position: 0,
			Done:     true,
			Content:  "Define proto",
		}},
		Note: &workitemsv1.WorkItemNote{
			Revision: 1,
			Markdown: "Notes",
		},
		SessionPlans: []*workitemsv1.SessionPlan{{
			SessionId: testWorkItemRef,
			ItemId:    "plan-1",
			UpdatedAt: now,
			Steps: []*workitemsv1.SessionPlanStep{{
				Text:   "Inspect transcript",
				Status: "in_progress",
			}},
		}},
		PullRequests: []*workitemsv1.WorkItemPullRequest{{
			Repo:           "acme/repo",
			Number:         42,
			Url:            "https://github.com/acme/repo/pull/42",
			Title:          "PAY-1: Ship host API",
			State:          "open",
			Draft:          false,
			ReviewDecision: "approved",
			CombinedCi:     workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS,
			UpdatedAt:      now,
		}},
	}
}

func (f *fakeWorkItemService) ListWorkItems(_ context.Context, req *connect.Request[workitemsv1.ListWorkItemsRequest]) (*connect.Response[workitemsv1.ListWorkItemsResponse], error) {
	f.listReq = req.Msg
	now := timestamppb.New(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))
	return connect.NewResponse(&workitemsv1.ListWorkItemsResponse{
		Items: []*workitemsv1.WorkItemSummary{{
			ItemId:         testWorkItemID,
			Kind:           workitemsv1.WorkItemKind_WORK_ITEM_KIND_LOCAL,
			BoardKey:       testWorkItemKey,
			Key:            testWorkItemKey,
			WorkspaceId:    testWorkspaceID,
			StatusCategory: workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO,
			Revision:       1,
			CreatedAt:      now,
			UpdatedAt:      now,
			Title:          testWorkItemTitle,
			PullRequests: []*workitemsv1.WorkItemPullRequest{{
				Repo:       "acme/repo",
				Number:     42,
				Url:        "https://github.com/acme/repo/pull/42",
				CombinedCi: workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS,
				UpdatedAt:  now,
			}},
		}},
		NextCursor:    "cur-2",
		PrReaderState: workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK,
	}), nil
}

func (f *fakeWorkItemService) GetWorkItem(_ context.Context, req *connect.Request[workitemsv1.GetWorkItemRequest]) (*connect.Response[workitemsv1.GetWorkItemResponse], error) {
	f.getReq = req.Msg
	return connect.NewResponse(&workitemsv1.GetWorkItemResponse{
		Item:          sampleProtoWorkItem(1, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO, false),
		PrReaderState: workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK,
	}), nil
}

func (f *fakeWorkItemService) CreateLocalWorkItem(_ context.Context, req *connect.Request[workitemsv1.CreateLocalWorkItemRequest]) (*connect.Response[workitemsv1.CreateLocalWorkItemResponse], error) {
	f.createReq = req.Msg
	if f.writeErr != nil {
		return nil, f.writeErr
	}
	return connect.NewResponse(&workitemsv1.CreateLocalWorkItemResponse{
		Item: sampleProtoWorkItem(1, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO, false),
	}), nil
}

func (f *fakeWorkItemService) LinkWorkItem(_ context.Context, req *connect.Request[workitemsv1.LinkWorkItemRequest]) (*connect.Response[workitemsv1.LinkWorkItemResponse], error) {
	f.linkReq = req.Msg
	now := timestamppb.New(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))
	return connect.NewResponse(&workitemsv1.LinkWorkItemResponse{
		Link: &workitemsv1.WorkItemLink{
			LinkId:     testWorkItemLink,
			ItemId:     testWorkItemID,
			TargetKind: req.Msg.GetTargetKind(),
			TargetRef:  req.Msg.GetTargetRef(),
			Source:     workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL,
			State:      workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED,
			FirstAt:    now,
			LastAt:     now,
		},
	}), nil
}

func (f *fakeWorkItemService) DismissLink(_ context.Context, req *connect.Request[workitemsv1.DismissLinkRequest]) (*connect.Response[workitemsv1.DismissLinkResponse], error) {
	f.dismissReq = req.Msg
	now := timestamppb.New(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))
	return connect.NewResponse(&workitemsv1.DismissLinkResponse{
		Link: &workitemsv1.WorkItemLink{
			LinkId:     testWorkItemLink,
			ItemId:     req.Msg.GetItemId(),
			TargetKind: req.Msg.GetTargetKind(),
			TargetRef:  req.Msg.GetTargetRef(),
			Source:     workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL,
			State:      workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_DISMISSED,
			FirstAt:    now,
			LastAt:     now,
		},
	}), nil
}

func (f *fakeWorkItemService) SetWorkItemRoots(_ context.Context, req *connect.Request[workitemsv1.SetWorkItemRootsRequest]) (*connect.Response[workitemsv1.SetWorkItemRootsResponse], error) {
	f.rootsReq = req.Msg
	return connect.NewResponse(&workitemsv1.SetWorkItemRootsResponse{
		Item: sampleProtoWorkItem(2, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO, false),
	}), nil
}

func (f *fakeWorkItemService) UpdateSteps(_ context.Context, req *connect.Request[workitemsv1.UpdateStepsRequest]) (*connect.Response[workitemsv1.UpdateStepsResponse], error) {
	f.stepsReq = req.Msg
	return connect.NewResponse(&workitemsv1.UpdateStepsResponse{
		Item: sampleProtoWorkItem(3, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO, false),
	}), nil
}

func (f *fakeWorkItemService) UpdateNote(_ context.Context, req *connect.Request[workitemsv1.UpdateNoteRequest]) (*connect.Response[workitemsv1.UpdateNoteResponse], error) {
	f.noteReq = req.Msg
	return connect.NewResponse(&workitemsv1.UpdateNoteResponse{
		Note: &workitemsv1.WorkItemNote{Revision: 2, Markdown: req.Msg.GetMarkdown()},
	}), nil
}

func (f *fakeWorkItemService) SetLocalStatus(_ context.Context, req *connect.Request[workitemsv1.SetLocalStatusRequest]) (*connect.Response[workitemsv1.SetLocalStatusResponse], error) {
	f.statusReq = req.Msg
	return connect.NewResponse(&workitemsv1.SetLocalStatusResponse{
		Item: sampleProtoWorkItem(4, req.Msg.GetStatusCategory(), false),
	}), nil
}

func (f *fakeWorkItemService) ArchiveWorkItem(_ context.Context, req *connect.Request[workitemsv1.ArchiveWorkItemRequest]) (*connect.Response[workitemsv1.ArchiveWorkItemResponse], error) {
	f.archiveReq = req.Msg
	return connect.NewResponse(&workitemsv1.ArchiveWorkItemResponse{
		Item: sampleProtoWorkItem(5, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE, true),
	}), nil
}

func (f *fakeWorkItemService) RestoreWorkItem(_ context.Context, req *connect.Request[workitemsv1.RestoreWorkItemRequest]) (*connect.Response[workitemsv1.RestoreWorkItemResponse], error) {
	f.restoreReq = req.Msg
	return connect.NewResponse(&workitemsv1.RestoreWorkItemResponse{
		Item: sampleProtoWorkItem(6, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE, false),
	}), nil
}

func (f *fakeWorkItemService) RefreshWorkItems(_ context.Context, req *connect.Request[workitemsv1.RefreshWorkItemsRequest]) (*connect.Response[workitemsv1.RefreshWorkItemsResponse], error) {
	f.refreshReq = req.Msg
	return connect.NewResponse(&workitemsv1.RefreshWorkItemsResponse{
		Scheduled:     req.Msg.GetItemIds(),
		PrReaderState: workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK,
	}), nil
}

func serveWorkItemsFake(t *testing.T, svc *fakeWorkItemService) *client.Client {
	t.Helper()
	mux := http.NewServeMux()
	mux.Handle(hostv1connect.NewHostServiceHandler(svc))
	mux.Handle(workitemsv1connect.NewWorkItemServiceHandler(svc))
	return dialUnixMux(t, testWorkItemSock, mux)
}

func TestClientWorkitemsRPCs(t *testing.T) {
	t.Parallel()
	ctx := testCtx(t)
	svc := &fakeWorkItemService{}
	c := serveWorkItemsFake(t, svc)

	assertClientWorkitemsListAndGet(t, ctx, c, svc)
	assertClientWorkitemsCreateAndLink(t, ctx, c, svc)
	assertClientWorkitemsRootsStepsNote(t, ctx, c, svc)
	assertClientWorkitemsStatusAndArchive(t, ctx, c)
	assertClientWorkitemsRefresh(t, ctx, c, svc)
}

func assertClientWorkitemsRefresh(t *testing.T, ctx context.Context, c *client.Client, svc *fakeWorkItemService) {
	t.Helper()
	res, err := c.RefreshWorkItems(ctx, []string{testWorkItemID})
	if err != nil || len(res.Scheduled) != 1 || res.PRReaderState != client.WorkItemPRReaderStateOK || len(svc.refreshReq.GetItemIds()) != 1 {
		t.Fatalf("RefreshWorkItems = (%+v, %v)", res, err)
	}
}

func assertClientWorkitemsListAndGet(t *testing.T, ctx context.Context, c *client.Client, svc *fakeWorkItemService) {
	t.Helper()
	assertClientWorkitemsList(t, ctx, c, svc)
	assertClientWorkitemsGet(t, ctx, c)
}

func assertClientWorkitemsList(t *testing.T, ctx context.Context, c *client.Client, svc *fakeWorkItemService) {
	t.Helper()
	page, err := c.ListWorkItems(ctx, &client.ListWorkItemsInput{
		WorkspaceID:     testWorkspaceID,
		StatusCategory:  client.WorkItemStatusTodo,
		IncludeArchived: true,
		View:            client.WorkItemViewMine,
		Cursor:          "cur-1",
		Limit:           50,
	})
	if err != nil {
		t.Fatalf("ListWorkItems: %v", err)
	}
	if len(page.Items) != 1 || page.NextCursor != "cur-2" || page.PRReaderState != client.WorkItemPRReaderStateOK || len(page.Items[0].PullRequests) != 1 || svc.listReq.GetView() != workitemsv1.WorkItemListView_WORK_ITEM_LIST_VIEW_MINE {
		t.Fatalf("ListWorkItems mismatch: page=%+v req=%+v", page, svc.listReq)
	}
}

func assertClientWorkitemsGet(t *testing.T, ctx context.Context, c *client.Client) {
	t.Helper()
	got, err := c.GetWorkItem(ctx, testWorkItemID)
	if err != nil {
		t.Fatalf("GetWorkItem: %v", err)
	}
	if got.ItemID != testWorkItemID || got.Key != testWorkItemKey || len(got.Steps) != 1 || got.Note == nil || len(got.SessionPlans) != 1 ||
		len(got.PullRequests) != 1 || got.PullRequests[0].CombinedCI != client.WorkItemCombinedCISuccess || got.PRReaderState != client.WorkItemPRReaderStateOK {
		t.Fatalf("GetWorkItem = %+v", got)
	}
}

func assertClientWorkitemsCreateAndLink(t *testing.T, ctx context.Context, c *client.Client, svc *fakeWorkItemService) {
	t.Helper()
	created, err := c.CreateLocalWorkItem(ctx, client.CreateLocalWorkItemInput{
		CommandID:      "cmd-1",
		WorkspaceID:    testWorkspaceID,
		Title:          testWorkItemTitle,
		StatusCategory: client.WorkItemStatusTodo,
	})
	if err != nil || created.Key != testWorkItemKey || svc.createReq.GetCommandId() != "cmd-1" {
		t.Fatalf("CreateLocalWorkItem = (%+v, %v)", created, err)
	}

	lnk, err := c.LinkWorkItem(ctx, &client.LinkWorkItemInput{
		WorkspaceID: testWorkspaceID,
		Key:         testWorkItemKey,
		TargetKind:  client.WorkItemTargetSession,
		TargetRef:   testWorkItemRef,
	})
	if err != nil || lnk.State != client.WorkItemLinkStateLinked || svc.linkReq.GetKey() != testWorkItemKey {
		t.Fatalf("LinkWorkItem = (%+v, %v)", lnk, err)
	}

	dismissed, err := c.DismissWorkItemLink(ctx, client.DismissWorkItemLinkInput{
		ItemID:     testWorkItemID,
		TargetKind: client.WorkItemTargetSession,
		TargetRef:  testWorkItemRef,
	})
	if err != nil || dismissed.State != client.WorkItemLinkStateDismissed {
		t.Fatalf("DismissWorkItemLink = (%+v, %v)", dismissed, err)
	}
}

func assertClientWorkitemsRootsStepsNote(t *testing.T, ctx context.Context, c *client.Client, svc *fakeWorkItemService) {
	t.Helper()
	rooted, err := c.SetWorkItemRoots(ctx, client.SetWorkItemRootsInput{
		ItemID:           testWorkItemID,
		ExpectedRevision: 1,
		Roots:            []client.WorkItemRootInput{{RootName: testRoot, Path: "/tmp/repo", Access: "rw"}},
	})
	if err != nil || rooted.Revision != 2 || len(svc.rootsReq.GetRoots()) != 1 {
		t.Fatalf("SetWorkItemRoots = (%+v, %v)", rooted, err)
	}

	stepped, err := c.UpdateWorkItemSteps(ctx, testWorkItemID, 2, []client.WorkItemStepInput{{Content: "Verify", Done: false}})
	if err != nil || stepped.Revision != 3 {
		t.Fatalf("UpdateWorkItemSteps = (%+v, %v)", stepped, err)
	}

	note, err := c.UpdateWorkItemNote(ctx, testWorkItemID, 1, "Updated")
	if err != nil || note.Revision != 2 || note.Markdown != "Updated" {
		t.Fatalf("UpdateWorkItemNote = (%+v, %v)", note, err)
	}
}

func assertClientWorkitemsStatusAndArchive(t *testing.T, ctx context.Context, c *client.Client) {
	t.Helper()
	moved, err := c.SetLocalWorkItemStatus(ctx, testWorkItemID, 3, client.WorkItemStatusDone)
	if err != nil || moved.StatusCategory != client.WorkItemStatusDone {
		t.Fatalf("SetLocalWorkItemStatus = (%+v, %v)", moved, err)
	}

	archived, err := c.ArchiveWorkItem(ctx, testWorkItemID, 4)
	if err != nil || archived.ArchivedAt == nil {
		t.Fatalf("ArchiveWorkItem = (%+v, %v)", archived, err)
	}

	restored, err := c.RestoreWorkItem(ctx, testWorkItemID, 5)
	if err != nil || restored.ArchivedAt != nil {
		t.Fatalf("RestoreWorkItem = (%+v, %v)", restored, err)
	}
}

func TestClientWorkitemsTopicDecode(t *testing.T) {
	t.Parallel()
	ctx := testCtx(t)
	c := serveWorkItemsFake(t, &fakeWorkItemService{})

	sub, err := c.Subscribe(ctx, client.TopicWorkitems, nil)
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	defer func() {
		if cerr := sub.Close(); cerr != nil {
			t.Errorf("close workitems stream: %v", cerr)
		}
	}()
	snapMsg, err := sub.Recv()
	if err != nil || snapMsg.Snapshot == nil {
		t.Fatalf("first message = (%+v, %v), want snapshot", snapMsg, err)
	}
	snap, err := client.DecodeWorkItemsSnapshot(snapMsg.Snapshot.State)
	if err != nil || len(snap.Items) != 1 || snap.Items[0].Key != testWorkItemKey {
		t.Fatalf("DecodeWorkItemsSnapshot = (%+v, %v)", snap, err)
	}
	evMsg, err := sub.Recv()
	if err != nil || evMsg.Event == nil {
		t.Fatalf("second message = (%+v, %v), want event", evMsg, err)
	}
	ev, err := client.DecodeWorkItemsEvent(evMsg.Event.Payload)
	if err != nil {
		t.Fatalf("DecodeWorkItemsEvent: %v", err)
	}
	if diff := cmp.Diff(client.WorkItemsEvent{
		ItemID:      testWorkItemID,
		WorkspaceID: testWorkspaceID,
		Kind:        client.WorkItemEventCreated,
		At:          time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC),
	}, ev); diff != "" {
		t.Fatalf("event mismatch (-want +got):\n%s", diff)
	}
}

func TestClientWorkitemsCodeOf(t *testing.T) {
	t.Parallel()
	ctx := testCtx(t)
	cerr := connect.NewError(connect.CodeFailedPrecondition, errTestWorkItemConflict)
	detail, err := connect.NewErrorDetail(&hostv1.ErrorDetail{
		Code:            client.WorkitemsCodeRevisionConflict,
		CurrentRevision: 7,
	})
	if err != nil {
		t.Fatalf("NewErrorDetail: %v", err)
	}
	cerr.AddDetail(detail)

	c := serveWorkItemsFake(t, &fakeWorkItemService{writeErr: cerr})
	_, rpcErr := c.CreateLocalWorkItem(ctx, client.CreateLocalWorkItemInput{
		CommandID:   "cmd-err",
		WorkspaceID: testWorkspaceID,
		Title:       "Conflict",
	})
	if rpcErr == nil {
		t.Fatal("expected error, got nil")
	}
	if code, ok := client.WorkitemsCodeOf(rpcErr); !ok || code != client.WorkitemsCodeRevisionConflict {
		t.Fatalf("WorkitemsCodeOf = (%q, %v), want %q", code, ok, client.WorkitemsCodeRevisionConflict)
	}
}
