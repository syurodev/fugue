package client

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/timestamppb"

	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/memory/v1/memoryv1connect"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	sessiontoolsv1 "github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/sessiontools/v1/sessiontoolsv1connect"
	tasksv1 "github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1/tasksv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
)

var (
	errCovClose = errors.New("close err")
	errCovOp    = errors.New("op err")
	errCovBoom  = errors.New("boom")
)

type errCloser struct{ err error }

func (e errCloser) Close() error { return e.err }

type coverageSessionHost struct {
	sessiontoolsv1connect.UnimplementedSessionToolServiceHandler
	err error
}

func (h *coverageSessionHost) GetInstructions(_ context.Context, _ *connect.Request[sessiontoolsv1.GetInstructionsRequest]) (*connect.Response[sessiontoolsv1.GetInstructionsResponse], error) {
	if h.err != nil {
		return nil, h.err
	}
	return connect.NewResponse(&sessiontoolsv1.GetInstructionsResponse{Instructions: "workspace memory"}), nil
}

type coverageMemoryHost struct {
	memoryv1connect.UnimplementedMemoryServiceHandler
	err error
}

func (h *coverageMemoryHost) ExportMemory(_ context.Context, req *connect.Request[memoryv1.ExportMemoryRequest]) (*connect.Response[memoryv1.ExportMemoryResponse], error) {
	if h.err != nil {
		return nil, h.err
	}
	return connect.NewResponse(&memoryv1.ExportMemoryResponse{Content: []byte("ws:" + req.Msg.GetWorkspaceId())}), nil
}

type coverageTaskHost struct {
	tasksv1connect.UnimplementedTaskServiceHandler
	err error
}

func (h *coverageTaskHost) PruneWorktrees(_ context.Context, _ *connect.Request[tasksv1.PruneWorktreesRequest]) (*connect.Response[tasksv1.PruneWorktreesResponse], error) {
	if h.err != nil {
		return nil, h.err
	}
	return connect.NewResponse(&tasksv1.PruneWorktreesResponse{
		RemovedWorktrees:    []string{"wt-1"},
		RemovedBranches:     []string{"br-1"},
		RemovedAdminEntries: 2,
	}), nil
}

func TestMemoryProtoMappersCoverage(t *testing.T) {
	t.Parallel()
	for _, k := range []string{MemoryKindPinned, MemoryKindFact, MemoryKindDecision, MemoryKindConvention, MemoryKindHowto, MemoryKindNote, AccountStateUnknown} {
		_ = memoryKindFromProto(memoryKindToProto(k))
	}
	_ = memoryKindFromProto(memoryv1.MemoryKind(99))
	for _, a := range []string{MemoryAuthorUser, MemoryAuthorAgent, AccountStateUnknown} {
		_ = memoryAuthorFromProto(memoryAuthorToProto(a))
	}
	_ = memoryAuthorFromProto(memoryv1.MemoryAuthor(99))
	for _, v := range []string{MemoryValidityValid, MemoryValiditySuperseded, MemoryValidityInvalid, AccountStateUnknown} {
		_ = memoryValidityFromProto(memoryValidityToProto(v))
	}
	_ = memoryValidityFromProto(memoryv1.MemoryValidity(99))
	for _, f := range []memoryv1.MemoryFreshness{
		memoryv1.MemoryFreshness_MEMORY_FRESHNESS_FRESH,
		memoryv1.MemoryFreshness_MEMORY_FRESHNESS_STALE,
		memoryv1.MemoryFreshness_MEMORY_FRESHNESS_UNKNOWN,
		memoryv1.MemoryFreshness_MEMORY_FRESHNESS_UNSPECIFIED,
		memoryv1.MemoryFreshness(99),
	} {
		_ = memoryFreshnessFromProto(f)
	}
	for _, op := range []memoryv1.MemoryOperation{
		memoryv1.MemoryOperation_MEMORY_OPERATION_ADD,
		memoryv1.MemoryOperation_MEMORY_OPERATION_UPDATE,
		memoryv1.MemoryOperation_MEMORY_OPERATION_INVALIDATE,
		memoryv1.MemoryOperation_MEMORY_OPERATION_RESTORE,
		memoryv1.MemoryOperation_MEMORY_OPERATION_VERIFY,
		memoryv1.MemoryOperation_MEMORY_OPERATION_UNSPECIFIED,
		memoryv1.MemoryOperation(99),
	} {
		_ = memoryOperationFromProto(op)
	}
	for _, cls := range []memoryv1.MemoryImportClass{
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_ADD,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_SKIP,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_CONFLICT,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_LABEL_CONFLICT,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_REJECTED,
		memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_UNSPECIFIED,
		memoryv1.MemoryImportClass(99),
	} {
		_ = memoryImportClassFromProto(cls)
	}
	for _, ch := range []string{MemoryImportChoiceKeepLocal, MemoryImportChoiceTakeImported, MemoryImportChoiceKeepBoth, MemoryImportChoiceSkip, MemoryImportChoiceRename, AccountStateUnknown} {
		_ = memoryImportChoiceFromProto(memoryImportChoiceToProto(ch))
	}
	_ = memoryImportChoiceFromProto(memoryv1.MemoryImportChoice(99))
}

func TestWorkItemsStatusAndTargetMappersCoverage(t *testing.T) {
	t.Parallel()
	for _, s := range []string{WorkItemStatusTodo, WorkItemStatusInProgress, WorkItemStatusDone, AccountStateUnknown} {
		_ = workItemStatusFromProto(workItemStatusToProto(s))
	}
	_ = workItemStatusFromProto(workitemsv1.WorkItemStatusCategory(99))
	for _, k := range []workitemsv1.WorkItemKind{
		workitemsv1.WorkItemKind_WORK_ITEM_KIND_JIRA,
		workitemsv1.WorkItemKind_WORK_ITEM_KIND_LOCAL,
		workitemsv1.WorkItemKind_WORK_ITEM_KIND_UNSPECIFIED,
		workitemsv1.WorkItemKind(99),
	} {
		_ = workItemKindFromProto(k)
	}
	for _, v := range []string{WorkItemViewAll, WorkItemViewMine, AccountStateUnknown} {
		_ = workItemListViewToProto(v)
	}
	for _, tk := range []string{WorkItemTargetSession, WorkItemTargetTeam, WorkItemTargetBranch, WorkItemTargetPR, AccountStateUnknown} {
		_ = workItemTargetKindFromProto(workItemTargetKindToProto(tk))
	}
	_ = workItemTargetKindFromProto(workitemsv1.WorkItemLinkTargetKind(99))
	for _, ss := range []workitemsv1.WorkItemSnapshotSource{
		workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_OAUTH,
		workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_TRANSCRIPT,
		workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_UNSPECIFIED,
		workitemsv1.WorkItemSnapshotSource(99),
	} {
		_ = workItemSnapshotSourceFromProto(ss)
	}
}

func TestWorkItemsLinkAndCIMappersCoverage(t *testing.T) {
	t.Parallel()
	for _, ls := range []workitemsv1.WorkItemLinkSource{
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PROMPT,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MCP_READ,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_BRANCH,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_PR,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MENTION,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_MANUAL,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_PROPOSAL,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_TEAM_TASK,
		workitemsv1.WorkItemLinkSource_WORK_ITEM_LINK_SOURCE_UNSPECIFIED,
		workitemsv1.WorkItemLinkSource(99),
	} {
		_ = workItemLinkSourceFromProto(ls)
	}
	for _, st := range []workitemsv1.WorkItemLinkState{
		workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_LINKED,
		workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_SUGGESTED,
		workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_DISMISSED,
		workitemsv1.WorkItemLinkState_WORK_ITEM_LINK_STATE_UNSPECIFIED,
		workitemsv1.WorkItemLinkState(99),
	} {
		_ = workItemLinkStateFromProto(st)
	}
	for _, rs := range []workitemsv1.WorkItemPRReaderState{
		workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_OK,
		workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_MISSING,
		workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_GH_LOGGED_OUT,
		workitemsv1.WorkItemPRReaderState_WORK_ITEM_PR_READER_STATE_UNSPECIFIED,
		workitemsv1.WorkItemPRReaderState(99),
	} {
		_ = workItemPRReaderStateFromProto(rs)
	}
	for _, ci := range []workitemsv1.WorkItemCombinedCI{
		workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_NONE,
		workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_SUCCESS,
		workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_PENDING,
		workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_FAILURE,
		workitemsv1.WorkItemCombinedCI_WORK_ITEM_COMBINED_CI_UNSPECIFIED,
		workitemsv1.WorkItemCombinedCI(99),
	} {
		_ = workItemCombinedCIFromProto(ci)
	}
}

func TestWorkItemsStructsCoverage(t *testing.T) {
	t.Parallel()
	if workItemSnapshotFromProto(nil) != nil || workItemPRsFromProto(nil) != nil || interactionOptionsFromProto(nil) != nil {
		t.Fatal("expected nil for nil inputs")
	}
	now := timestamppb.New(time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC))
	snap := workItemSnapshotFromProto(&workitemsv1.WorkItemSnapshot{
		Source:         workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_OAUTH,
		StatusName:     "In Progress",
		StatusCategory: workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS,
		FetchedAt:      now,
		Title:          "Title",
	})
	if snap == nil || snap.Source != WorkItemSnapshotOAuth || snap.FetchedAt.IsZero() {
		t.Fatalf("unexpected snapshot: %+v", snap)
	}
	if got := workItemLinkFromProto(nil); got.LinkID != "" {
		t.Fatalf("expected zero link, got %+v", got)
	}
}

func TestSessionPlansAndOptionsCoverage(t *testing.T) {
	t.Parallel()
	now := timestamppb.New(time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC))
	plans := sessionPlansFromProto([]*workitemsv1.SessionPlan{{
		SessionId: "s-1",
		ItemId:    "wi-1",
		UpdatedAt: now,
		Steps:     []*workitemsv1.SessionPlanStep{{Text: "do", Status: "pending"}},
	}})
	if len(plans) != 1 || plans[0].UpdatedAt.IsZero() || len(plans[0].Steps) != 1 {
		t.Fatalf("unexpected plans: %+v", plans)
	}
	opts := interactionOptionsFromProto([]*interactionv1.Option{{Id: "o1", Label: "Yes", Description: "Proceed"}})
	if len(opts) != 1 || opts[0].ID != "o1" {
		t.Fatalf("unexpected options: %+v", opts)
	}
	closeBestEffort(errCloser{err: errCovClose})
}

func TestFormattingAndAttachmentMediaTypesCoverage(t *testing.T) {
	t.Parallel()
	tok := NewSessionToken("secret")
	if !strings.Contains(tok.GoString(), redactedText) || fmt.Sprintf("%s", tok) != redactedText {
		t.Fatalf("unexpected token formatting: %q", tok.GoString())
	}
	vr := VaultSetupResult{Status: VaultStatus{State: "ready"}, RecoveryKey: []byte("rk")}
	if !strings.Contains(fmt.Sprintf("%s", vr), redactedMask) {
		t.Fatalf("unexpected vault formatting")
	}
	for _, tc := range []struct {
		name string
		head []byte
		want string
	}{
		{"a.jpg", nil, "image/jpeg"},
		{"a.gif", nil, "image/gif"},
		{"a.webp", nil, "image/webp"},
		{"a.pdf", nil, mediaPDF},
		{"a.go", nil, mediaPlain},
		{"raw", []byte("%PDF-1.4\n"), mediaPDF},
		{"txt", []byte("hello world"), mediaPlain},
	} {
		if got := AttachmentMediaType(tc.name, tc.head); got != tc.want {
			t.Fatalf("AttachmentMediaType(%q) = %q, want %q", tc.name, got, tc.want)
		}
	}
}

func TestMemoryExportFileHelpersCoverage(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	out := filepath.Join(dir, "export.md")
	if err := WriteMemoryExportFile(out, []byte("# mem\n")); err != nil {
		t.Fatalf("WriteMemoryExportFile: %v", err)
	}
	if err := WriteMemoryExportFile(filepath.Join(dir, "missing", "export.md"), []byte("x")); err == nil {
		t.Fatal("expected error for missing parent dir")
	}
	f, err := os.CreateTemp(dir, "closed-*")
	if err != nil {
		t.Fatalf("CreateTemp: %v", err)
	}
	if cErr := f.Close(); cErr != nil {
		t.Fatalf("Close: %v", cErr)
	}
	if wErr := writeAndSyncTemp(f, []byte("x")); wErr == nil {
		t.Fatal("expected writeAndSyncTemp error on closed file")
	}
	if cErr := closeWithErr("op", errCovOp, errCovClose); cErr == nil || !strings.Contains(cErr.Error(), "close:") {
		t.Fatalf("unexpected closeWithErr: %v", cErr)
	}
	if cErr := closeWithErr("op", errCovOp, nil); cErr == nil || strings.Contains(cErr.Error(), "close:") {
		t.Fatalf("unexpected closeWithErr without closeErr: %v", cErr)
	}
}

func TestClientRPCsCoverage(t *testing.T) {
	t.Parallel()
	mux := http.NewServeMux()
	sh := &coverageSessionHost{}
	mh := &coverageMemoryHost{}
	th := &coverageTaskHost{}
	sp, shdl := sessiontoolsv1connect.NewSessionToolServiceHandler(sh)
	mp, mhdl := memoryv1connect.NewMemoryServiceHandler(mh)
	tp, thdl := tasksv1connect.NewTaskServiceHandler(th)
	mux.Handle(sp, shdl)
	mux.Handle(mp, mhdl)
	mux.Handle(tp, thdl)
	srv := httptest.NewServer(mux)
	defer srv.Close()

	hc := srv.Client()
	sc := &SessionClient{hc: hc, tools: sessiontoolsv1connect.NewSessionToolServiceClient(hc, srv.URL)}
	cl := &Client{hc: hc, base: srv.URL}
	ctx := t.Context()

	if ins, iErr := sc.Instructions(ctx); iErr != nil || ins != "workspace memory" {
		t.Fatalf("Instructions = (%q, %v)", ins, iErr)
	}
	if exp, eErr := cl.ExportMemory(ctx, "ws-1"); eErr != nil || string(exp) != "ws:ws-1" {
		t.Fatalf("ExportMemory = (%q, %v)", exp, eErr)
	}
	if pr, pErr := cl.PruneWorktrees(ctx, 2*time.Second); pErr != nil || pr.RemovedAdminEntries != 2 {
		t.Fatalf("PruneWorktrees = (%+v, %v)", pr, pErr)
	}
	if _, pErr := cl.PruneWorktrees(ctx, -time.Second); pErr == nil {
		t.Fatal("expected invalid retention error")
	}

	boom := connect.NewError(connect.CodeInternal, errCovBoom)
	sh.err, mh.err, th.err = boom, boom, boom
	if _, iErr := sc.Instructions(ctx); iErr == nil {
		t.Fatal("expected Instructions error")
	}
	if _, eErr := cl.ExportMemory(ctx, "ws-1"); eErr == nil {
		t.Fatal("expected ExportMemory error")
	}
	if _, pErr := cl.PruneWorktrees(ctx, 0); pErr == nil {
		t.Fatal("expected PruneWorktrees error")
	}
}

func TestAdditionalProtoMappersCoverage(t *testing.T) {
	t.Parallel()
	for _, op := range []string{MemoryOpAdd, MemoryOpUpdate, MemoryOpInvalidate, AccountStateUnknown} {
		_ = writeEntryOpToProto(op)
	}
	for _, k := range []secretsv1.SecretScopeKind{
		secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_GLOBAL,
		secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_WORKSPACE,
		secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_UNSPECIFIED,
		secretsv1.SecretScopeKind(99),
	} {
		_ = secretScopeKindFromProto(k)
	}
	for _, m := range []vendorsv1.PermissionModeSwitch{
		vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_IMMEDIATE,
		vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_NEXT_TURN,
		vendorsv1.PermissionModeSwitch_PERMISSION_MODE_SWITCH_UNSPECIFIED,
		vendorsv1.PermissionModeSwitch(99),
	} {
		_ = modeSwitchString(m)
	}
}

func TestAdditionalProtoNilAndDecodeCoverage(t *testing.T) {
	t.Parallel()
	if memorySearchResultFromProto(nil).ID != "" || memoryProvenanceFromProto(nil).Principal != "" || channelLineFromProto(nil).Kind != "" {
		t.Fatal("expected zero structs for nil inputs")
	}
	if workItemSummaryFromProto(nil).ItemID != "" || workItemFromProto(nil).ItemID != "" || pendingInteractionFromProto(nil).Tool != "" {
		t.Fatal("expected zero structs for nil workitem/interaction")
	}
	now := timestamppb.New(time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC))
	if sum := workItemSummaryFromProto(&workitemsv1.WorkItemSummary{ItemId: "wi-2", ArchivedAt: now, CreatedAt: now, UpdatedAt: now}); sum.ArchivedAt == nil {
		t.Fatalf("unexpected summary: %+v", sum)
	}
	if _, err := DecodeMemoryTopicSnapshot(nil); err == nil {
		t.Fatal("expected error for nil snapshot")
	}
	if _, err := DecodeMemoryTopicSnapshot([]byte("{bad")); err == nil {
		t.Fatal("expected error for invalid snapshot json")
	}
	if _, err := ReadMemoryImportFile(filepath.Join(t.TempDir(), "missing.md"), 1024); err == nil {
		t.Fatal("expected error for missing import file")
	}
}
