package client_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/memory/v1/memoryv1connect"
)

type fakeMemoryService struct {
	hostv1connect.UnimplementedHostServiceHandler
	listReq    *memoryv1.ListEntriesRequest
	searchReq  *memoryv1.SearchEntriesRequest
	getReq     *memoryv1.GetEntryRequest
	historyReq *memoryv1.GetEntryHistoryRequest
	writeReq   *memoryv1.WriteEntryRequest
	verifyReq  *memoryv1.VerifyEntryRequest
	restoreReq *memoryv1.RestoreEntryRequest
	previewReq *memoryv1.PreviewImportRequest
	applyReq   *memoryv1.ApplyImportRequest
	writeErr   error
	eventCh    chan *hostv1.SubscribeResponse
}

func (f *fakeMemoryService) Hello(_ context.Context, _ *connect.Request[hostv1.HelloRequest]) (*connect.Response[hostv1.HelloResponse], error) {
	return connect.NewResponse(&hostv1.HelloResponse{HostVersion: "v1", ApiVersion: "v1"}), nil
}

func (f *fakeMemoryService) Subscribe(ctx context.Context, req *connect.Request[hostv1.SubscribeRequest], stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	if req.Msg.GetTopic() != client.TopicMemory {
		return connect.NewError(connect.CodeNotFound, errTestMemoryConflict)
	}
	snapState, err := json.Marshal(client.MemoryTopicSnapshot{Unverified: map[string]int{testWorkspaceID: 1}})
	if err != nil {
		return fmt.Errorf("marshal memory snapshot: %w", err)
	}
	if sErr := stream.Send(&hostv1.SubscribeResponse{
		Kind: &hostv1.SubscribeResponse_Snapshot{Snapshot: &hostv1.SnapshotEvent{
			Sequence: 1, IncarnationId: "inc-mem-1", State: snapState,
		}},
	}); sErr != nil {
		return fmt.Errorf("send memory snapshot: %w", sErr)
	}
	if f.eventCh != nil {
		select {
		case msg := <-f.eventCh:
			if sErr := stream.Send(msg); sErr != nil {
				return fmt.Errorf("send memory event: %w", sErr)
			}
		case <-ctx.Done():
			return fmt.Errorf("wait memory event: %w", ctx.Err())
		}
	}
	if eErr := stream.Send(&hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{End: &hostv1.StreamEnd{}}}); eErr != nil {
		return fmt.Errorf("send memory end: %w", eErr)
	}
	return nil
}

const (
	testMemoryID    = "mem-1"
	testMemoryLabel = "auth-flow"
	testMemoryHash  = "abc"
	testPreviewID   = "prev-1"
	testMemorySock  = "memory.sock"
)

var errTestMemoryConflict = errors.New("conflict")

func serveMemoryFake(t *testing.T, svc *fakeMemoryService) *client.Client {
	t.Helper()
	mux := http.NewServeMux()
	mux.Handle(hostv1connect.NewHostServiceHandler(svc))
	mux.Handle(memoryv1connect.NewMemoryServiceHandler(svc))
	return dialUnixMux(t, testMemorySock, mux)
}

func dialUnixMux(t *testing.T, sockName string, h http.Handler) *client.Client {
	t.Helper()
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "unix", filepath.Join(shortDir(t), sockName))
	if err != nil {
		t.Fatal(err)
	}
	testSetMode(t, ln.Addr().String(), 0o600) // as the host creates it
	var protos http.Protocols
	protos.SetHTTP2(true)
	protos.SetUnencryptedHTTP2(true)
	srv := httptest.NewUnstartedServer(h)
	srv.Listener = ln
	srv.Config.Protocols = &protos
	srv.Start()
	t.Cleanup(srv.Close)

	c, err := client.DialTrusted(t.Context(), ln.Addr().String(), appParams())
	if err != nil {
		t.Fatalf("dial unix fake host: %v", err)
	}
	t.Cleanup(func() { c.Close() })
	return c
}

func sampleMemoryProtoEntry(rev uint64, verified bool) *memoryv1.MemoryEntry {
	return &memoryv1.MemoryEntry{
		Id:          testMemoryID,
		WorkspaceId: testWorkspaceID,
		Kind:        memoryv1.MemoryKind_MEMORY_KIND_FACT,
		Label:       testMemoryLabel,
		Summary:     "Auth summary",
		Body:        "Auth body",
		Keywords:    []string{"auth"},
		Anchors:     []*memoryv1.MemoryAnchor{{RootName: testRoot, RelPath: "auth.go", ContentHash: testMemoryHash}},
		AnchorStatuses: []*memoryv1.MemoryAnchorStatus{{
			RootName:    testRoot,
			RelPath:     "auth.go",
			ContentHash: testMemoryHash,
			Freshness:   memoryv1.MemoryFreshness_MEMORY_FRESHNESS_FRESH,
		}},
		Author:    memoryv1.MemoryAuthor_MEMORY_AUTHOR_USER,
		Verified:  verified,
		Validity:  memoryv1.MemoryValidity_MEMORY_VALIDITY_VALID,
		Revision:  rev,
		UpdatedAt: timestamppb.New(time.Date(2026, 11, 28, 12, 0, 0, 0, time.UTC)),
		Freshness: memoryv1.MemoryFreshness_MEMORY_FRESHNESS_FRESH,
	}
}

func (f *fakeMemoryService) ListEntries(_ context.Context, req *connect.Request[memoryv1.ListEntriesRequest]) (*connect.Response[memoryv1.ListEntriesResponse], error) {
	f.listReq = req.Msg
	return connect.NewResponse(&memoryv1.ListEntriesResponse{Entries: []*memoryv1.MemoryEntry{sampleMemoryProtoEntry(1, false)}}), nil
}

func (f *fakeMemoryService) SearchEntries(_ context.Context, req *connect.Request[memoryv1.SearchEntriesRequest]) (*connect.Response[memoryv1.SearchEntriesResponse], error) {
	f.searchReq = req.Msg
	return connect.NewResponse(&memoryv1.SearchEntriesResponse{
		Results: []*memoryv1.MemorySearchResult{{
			Id:        testMemoryID,
			Label:     testMemoryLabel,
			Kind:      memoryv1.MemoryKind_MEMORY_KIND_FACT,
			Summary:   "Auth summary",
			Snippet:   "Auth...",
			Author:    memoryv1.MemoryAuthor_MEMORY_AUTHOR_USER,
			Verified:  true,
			Freshness: memoryv1.MemoryFreshness_MEMORY_FRESHNESS_FRESH,
			Revision:  2,
		}},
		Approximate: true,
	}), nil
}

func (f *fakeMemoryService) GetEntry(_ context.Context, req *connect.Request[memoryv1.GetEntryRequest]) (*connect.Response[memoryv1.GetEntryResponse], error) {
	f.getReq = req.Msg
	return connect.NewResponse(&memoryv1.GetEntryResponse{Entry: sampleMemoryProtoEntry(2, true)}), nil
}

func (f *fakeMemoryService) GetEntryHistory(_ context.Context, req *connect.Request[memoryv1.GetEntryHistoryRequest]) (*connect.Response[memoryv1.GetEntryHistoryResponse], error) {
	f.historyReq = req.Msg
	return connect.NewResponse(&memoryv1.GetEntryHistoryResponse{
		History: []*memoryv1.MemoryHistoryEntry{{
			HistoryId:   10,
			EntryId:     testMemoryID,
			WorkspaceId: testWorkspaceID,
			Revision:    1,
			Op:          memoryv1.MemoryOperation_MEMORY_OPERATION_ADD,
			Kind:        memoryv1.MemoryKind_MEMORY_KIND_FACT,
			Label:       "auth-flow",
			Author:      memoryv1.MemoryAuthor_MEMORY_AUTHOR_AGENT,
			Validity:    memoryv1.MemoryValidity_MEMORY_VALIDITY_VALID,
			WrittenAt:   timestamppb.New(time.Date(2026, 11, 28, 11, 0, 0, 0, time.UTC)),
		}},
	}), nil
}

func (f *fakeMemoryService) WriteEntry(_ context.Context, req *connect.Request[memoryv1.WriteEntryRequest]) (*connect.Response[memoryv1.WriteEntryResponse], error) {
	f.writeReq = req.Msg
	if f.writeErr != nil {
		return nil, f.writeErr
	}
	if f.eventCh != nil {
		count := 2
		payload, err := json.Marshal(client.MemoryWrittenEvent{
			EntryID:         testMemoryID,
			WorkspaceID:     req.Msg.GetWorkspaceId(),
			Revision:        2,
			Author:          client.MemoryAuthorAgent,
			Op:              client.MemoryOpAdd,
			UnverifiedCount: &count,
		})
		if err != nil {
			return nil, fmt.Errorf("marshal memory event: %w", err)
		}
		f.eventCh <- &hostv1.SubscribeResponse{
			Kind: &hostv1.SubscribeResponse_Event{Event: &hostv1.HostEvent{
				Sequence: 2, Type: client.EventMemoryEntryWritten, Payload: payload,
			}},
		}
	}
	return connect.NewResponse(&memoryv1.WriteEntryResponse{Entry: sampleMemoryProtoEntry(2, true)}), nil
}

func (f *fakeMemoryService) VerifyEntry(_ context.Context, req *connect.Request[memoryv1.VerifyEntryRequest]) (*connect.Response[memoryv1.VerifyEntryResponse], error) {
	f.verifyReq = req.Msg
	return connect.NewResponse(&memoryv1.VerifyEntryResponse{Entry: sampleMemoryProtoEntry(3, true)}), nil
}

func (f *fakeMemoryService) RestoreEntry(_ context.Context, req *connect.Request[memoryv1.RestoreEntryRequest]) (*connect.Response[memoryv1.RestoreEntryResponse], error) {
	f.restoreReq = req.Msg
	return connect.NewResponse(&memoryv1.RestoreEntryResponse{Entry: sampleMemoryProtoEntry(4, true)}), nil
}

func (f *fakeMemoryService) ExportMemory(_ context.Context, _ *connect.Request[memoryv1.ExportMemoryRequest]) (*connect.Response[memoryv1.ExportMemoryResponse], error) {
	return connect.NewResponse(&memoryv1.ExportMemoryResponse{Content: []byte("exported")}), nil
}

func (f *fakeMemoryService) PreviewImport(_ context.Context, req *connect.Request[memoryv1.PreviewImportRequest]) (*connect.Response[memoryv1.PreviewImportResponse], error) {
	f.previewReq = req.Msg
	return connect.NewResponse(&memoryv1.PreviewImportResponse{
		PreviewId:     "prev-1",
		WorkspaceName: "alpha",
		Items: []*memoryv1.MemoryImportPreviewItem{{
			ItemId:        "item-1",
			EntryId:       "mem-1",
			Label:         "auth-flow",
			ItemClass:     memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_CONFLICT,
			DefaultChoice: memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_TAKE_IMPORTED,
			Local:         sampleMemoryProtoEntry(1, false),
			Imported:      sampleMemoryProtoEntry(2, true),
		}},
	}), nil
}

func (f *fakeMemoryService) ApplyImport(_ context.Context, req *connect.Request[memoryv1.ApplyImportRequest]) (*connect.Response[memoryv1.ApplyImportResponse], error) {
	f.applyReq = req.Msg
	return connect.NewResponse(&memoryv1.ApplyImportResponse{
		Written: []*memoryv1.MemoryEntry{sampleMemoryProtoEntry(5, true)},
		Added:   1,
		Updated: 2,
		Skipped: 3,
	}), nil
}

func TestMemoryClientRPCsAndCodeOf(t *testing.T) {
	t.Parallel()
	svc := &fakeMemoryService{}
	c := serveMemoryFake(t, svc)
	ctx := t.Context()

	assertMemoryListSearchRPCs(ctx, t, c)
	assertMemoryGetHistoryRPCs(ctx, t, c)
	assertMemoryWriteRPCs(ctx, t, c)
	assertMemoryImportRPCs(ctx, t, c)
	assertMemoryErrorCode(ctx, t, c, svc)
}

func assertMemoryListSearchRPCs(ctx context.Context, t *testing.T, c *client.Client) {
	t.Helper()
	entries, err := c.ListMemoryEntries(ctx, client.ListMemoryInput{WorkspaceID: testWorkspaceID, Kind: client.MemoryKindFact})
	if err != nil || len(entries) != 1 || entries[0].Label != testMemoryLabel {
		t.Fatalf("ListMemoryEntries = (%+v, %v)", entries, err)
	}
	search, err := c.SearchMemoryEntries(ctx, &client.SearchMemoryInput{WorkspaceID: testWorkspaceID, Query: "auth"})
	if err != nil || !search.Approximate || len(search.Results) != 1 {
		t.Fatalf("SearchMemoryEntries = (%+v, %v)", search, err)
	}
}

func assertMemoryGetHistoryRPCs(ctx context.Context, t *testing.T, c *client.Client) {
	t.Helper()
	entry, err := c.GetMemoryEntry(ctx, testWorkspaceID, testMemoryID, "")
	if err != nil || !entry.Verified || len(entry.AnchorStatuses) != 1 {
		t.Fatalf("GetMemoryEntry = (%+v, %v)", entry, err)
	}
	hist, err := c.GetMemoryEntryHistory(ctx, testWorkspaceID, testMemoryID)
	if err != nil || len(hist) != 1 || hist[0].Op != client.MemoryOpAdd {
		t.Fatalf("GetMemoryEntryHistory = (%+v, %v)", hist, err)
	}
}

func assertMemoryWriteRPCs(ctx context.Context, t *testing.T, c *client.Client) {
	t.Helper()
	if _, err := c.WriteMemoryEntry(ctx, &client.WriteMemoryInput{WorkspaceID: testWorkspaceID, Op: client.MemoryOpUpdate, ID: testMemoryID, ExpectedRevision: 1, Kind: client.MemoryKindFact, Label: testMemoryLabel}); err != nil {
		t.Fatalf("WriteMemoryEntry: %v", err)
	}
	if _, err := c.VerifyMemoryEntry(ctx, testWorkspaceID, testMemoryID, 2); err != nil {
		t.Fatalf("VerifyMemoryEntry: %v", err)
	}
	if _, err := c.RestoreMemoryEntry(ctx, testWorkspaceID, testMemoryID, 1, 3); err != nil {
		t.Fatalf("RestoreMemoryEntry: %v", err)
	}
}

func assertMemoryImportRPCs(ctx context.Context, t *testing.T, c *client.Client) {
	t.Helper()
	prev, err := c.PreviewMemoryImport(ctx, testWorkspaceID, []byte("---\n"))
	if err != nil || prev.PreviewID != testPreviewID || len(prev.Items) != 1 || prev.Items[0].DefaultChoice != client.MemoryImportChoiceTakeImported {
		t.Fatalf("PreviewMemoryImport = (%+v, %v)", prev, err)
	}
	res, err := c.ApplyMemoryImport(ctx, &client.ApplyMemoryImportInput{
		WorkspaceID: testWorkspaceID,
		PreviewID:   testPreviewID,
		Choices:     []client.MemoryImportChoiceInput{{ItemID: "item-1", Choice: client.MemoryImportChoiceKeepBoth}},
		ImportFile:  "export.md",
	})
	if err != nil || res.Added != 1 || res.Updated != 2 || res.Skipped != 3 {
		t.Fatalf("ApplyMemoryImport = (%+v, %v)", res, err)
	}
}

func assertMemoryErrorCode(ctx context.Context, t *testing.T, c *client.Client, svc *fakeMemoryService) {
	t.Helper()
	cerr := connect.NewError(connect.CodeFailedPrecondition, errTestMemoryConflict)
	det, derr := connect.NewErrorDetail(&hostv1.ErrorDetail{Code: client.MemoryCodeRevisionConflict})
	if derr != nil {
		t.Fatal(derr)
	}
	cerr.AddDetail(det)
	svc.writeErr = cerr
	_, err := c.WriteMemoryEntry(ctx, &client.WriteMemoryInput{WorkspaceID: testWorkspaceID, Op: client.MemoryOpUpdate, ID: testMemoryID, Kind: client.MemoryKindFact})
	if code, ok := client.MemoryCodeOf(err); !ok || code != client.MemoryCodeRevisionConflict {
		t.Fatalf("MemoryCodeOf = (%q, %v), want %q", code, ok, client.MemoryCodeRevisionConflict)
	}
}

func TestMemoryFileHelpers(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	outPath := filepath.Join(dir, "ws-memory.md")
	want := []byte("hello memory export")
	if err := client.WriteMemoryExportFile(outPath, want); err != nil {
		t.Fatalf("WriteMemoryExportFile: %v", err)
	}
	info, err := os.Stat(outPath)
	if err != nil {
		t.Fatalf("Stat: %v", err)
	}
	if perm := info.Mode().Perm(); perm != 0o600 {
		t.Fatalf("file mode = %#o, want 0600", perm)
	}
	got, err := client.ReadMemoryImportFile(outPath, 1024)
	if err != nil {
		t.Fatalf("ReadMemoryImportFile: %v", err)
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("ReadMemoryImportFile diff:\n%s", diff)
	}

	bigPath := filepath.Join(dir, "too-big.md")
	if err := os.WriteFile(bigPath, bytes.Repeat([]byte("a"), 1025), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := client.ReadMemoryImportFile(bigPath, 1024); !errors.Is(err, client.ErrMemoryImportFileTooLarge) {
		t.Fatalf("ReadMemoryImportFile(oversize) err = %v, want ErrMemoryImportFileTooLarge", err)
	}
}

func TestMemoryTopicStreamDecodesSnapshotAndEvent(t *testing.T) {
	t.Parallel()
	svc := &fakeMemoryService{eventCh: make(chan *hostv1.SubscribeResponse, 1)}
	c := serveMemoryFake(t, svc)
	ctx := t.Context()

	stream, err := c.Subscribe(ctx, client.TopicMemory, nil)
	if err != nil {
		t.Fatalf("Subscribe memory: %v", err)
	}
	defer func() {
		if cerr := stream.Close(); cerr != nil {
			t.Errorf("close memory stream: %v", cerr)
		}
	}()

	assertMemoryStreamSnapshot(t, stream, 1)

	if _, wErr := c.WriteMemoryEntry(ctx, &client.WriteMemoryInput{
		WorkspaceID: testWorkspaceID,
		Op:          client.MemoryOpAdd,
		Kind:        client.MemoryKindFact,
		Label:       testMemoryLabel,
		Summary:     "New memory summary",
		Body:        "New memory body",
	}); wErr != nil {
		t.Fatalf("WriteMemoryEntry: %v", wErr)
	}

	assertMemoryStreamEvent(t, stream, 2)
	if _, endErr := stream.Recv(); !errors.Is(endErr, client.ErrStreamEnded) {
		t.Fatalf("memory final Recv = %v, want ErrStreamEnded", endErr)
	}
}

func assertMemoryStreamSnapshot(t *testing.T, stream *client.Stream, wantCount int) {
	t.Helper()
	snapMsg, err := stream.Recv()
	if err != nil || snapMsg.Snapshot == nil {
		t.Fatalf("Recv snapshot = (%+v, %v)", snapMsg, err)
	}
	snap, err := client.DecodeMemoryTopicSnapshot(snapMsg.Snapshot.State)
	if err != nil || snap.Unverified[testWorkspaceID] != wantCount {
		t.Fatalf("DecodeMemoryTopicSnapshot = (%+v, %v), want unverified[%s]=%d", snap, err, testWorkspaceID, wantCount)
	}
}

func assertMemoryStreamEvent(t *testing.T, stream *client.Stream, wantCount int) {
	t.Helper()
	evMsg, err := stream.Recv()
	if err != nil || evMsg.Event == nil || evMsg.Event.Type != client.EventMemoryEntryWritten {
		t.Fatalf("Recv event = (%+v, %v)", evMsg, err)
	}
	ev, err := client.DecodeMemoryWrittenEvent(evMsg.Event.Payload)
	if err != nil || ev.UnverifiedCount == nil || *ev.UnverifiedCount != wantCount {
		t.Fatalf("DecodeMemoryWrittenEvent = (%+v, %v), want unverified_count=%d", ev, err, wantCount)
	}
}
