package hostapi

import (
	"math"
	"testing"

	"github.com/syurodev/fugue/internal/app"
	memoryv1 "github.com/syurodev/fugue/pkg/pb/fugue/memory/v1"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
)

func TestTasksProtoHelpers(t *testing.T) {
	t.Parallel()
	view := &app.TeamView{
		Summary: app.TeamSummaryView{
			TeamID: "t1", WorkspaceID: "ws1", SessionID: "s1",
			State: "running", WaitingReason: "none",
			TaskCount: 2, RunningCount: 1, AskingCount: 0, FailedCount: 0,
			LastSeq: 5, CreatedAt: 1000, UpdatedAt: 2000, EndedAt: 3000,
		},
		VaultLocked:      true,
		Title:            "team",
		Brief:            "brief",
		PendingRequestID: "req-1",
		Budget:           &app.TeamBudgetView{MaxAgents: 3, MaxDurationSeconds: 600},
		Tasks: []app.TaskNodeView{{
			TaskID: "n1", ParentTaskID: "root", RetryOf: "n0", Attempt: 2,
			HierarchyRole: "lead", CatalogRole: "coder", Vendor: "claude",
			Model: "opus", AccountID: "acc", State: "done", FailureCode: "",
			SessionID: "s2", Goal: "code", WriteScope: []string{"pkg/**"},
			DependsOn: []string{"n0"}, LastChannelSeq: 4, ElapsedMs: 500,
		}},
		DiffText:      "diff",
		DiffTruncated: true,
	}
	got := protoTeamView(view)
	if got.GetSummary().GetTeamId() != "t1" || got.GetBudget().GetMaxAgents() != 3 || len(got.GetTasks()) != 1 {
		t.Fatalf("protoTeamView = %+v", got)
	}
	if got.GetSummary().GetCreatedAt() == nil || got.GetSummary().GetUpdatedAt() == nil || got.GetSummary().GetEndedAt() == nil {
		t.Fatal("expected timestamps on TeamSummary")
	}

	line := protoChannelLine(&app.ChannelLineView{
		ChannelSeq: 1, Kind: "msg", SenderKind: "agent",
		SenderTaskID: "n1", RecipientTaskID: "n2", ThreadRoot: "n1",
		Attempt: 1, SourceSeq: 2, CreatedAt: 4000, Content: "hi",
	})
	if line.GetContent() != "hi" || line.GetCreatedAt() == nil {
		t.Fatalf("protoChannelLine = %+v", line)
	}

	if clampInt32(math.MaxInt32+10) != math.MaxInt32 || clampInt32(math.MinInt32-10) != math.MinInt32 || clampInt32(42) != 42 {
		t.Fatal("clampInt32 bounds mismatch")
	}
}

func TestMemoryImportProtoMappers(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		in   string
		want memoryv1.MemoryImportClass
	}{
		{app.MemoryImportClassAdd, memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_ADD},
		{app.MemoryImportClassSkip, memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_SKIP},
		{app.MemoryImportClassConflict, memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_CONFLICT},
		{app.MemoryImportClassLabelConflict, memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_LABEL_CONFLICT},
		{app.MemoryImportClassRejected, memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_REJECTED},
		{"unknown", memoryv1.MemoryImportClass_MEMORY_IMPORT_CLASS_UNSPECIFIED},
	} {
		if got := memoryImportClassToProto(tc.in); got != tc.want {
			t.Fatalf("memoryImportClassToProto(%q) = %v, want %v", tc.in, got, tc.want)
		}
	}

	for _, tc := range []struct {
		s string
		p memoryv1.MemoryImportChoice
	}{
		{app.MemoryImportChoiceKeepLocal, memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_KEEP_LOCAL},
		{app.MemoryImportChoiceTakeImported, memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_TAKE_IMPORTED},
		{app.MemoryImportChoiceKeepBoth, memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_KEEP_BOTH},
		{app.MemoryImportChoiceSkip, memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_SKIP},
		{app.MemoryImportChoiceRename, memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_RENAME},
	} {
		if got := memoryImportChoiceToProto(tc.s); got != tc.p {
			t.Fatalf("memoryImportChoiceToProto(%q) = %v, want %v", tc.s, got, tc.p)
		}
		gotStr, err := memoryImportChoiceFromProto(tc.p)
		if err != nil || gotStr != tc.s {
			t.Fatalf("memoryImportChoiceFromProto(%v) = (%q, %v), want %q", tc.p, gotStr, err, tc.s)
		}
	}
	if got := memoryImportChoiceToProto("other"); got != memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_UNSPECIFIED {
		t.Fatalf("unknown choice to proto = %v", got)
	}
	if got, err := memoryImportChoiceFromProto(memoryv1.MemoryImportChoice_MEMORY_IMPORT_CHOICE_UNSPECIFIED); err != nil || got != "" {
		t.Fatalf("unspecified choice = (%q, %v)", got, err)
	}
	if _, err := memoryImportChoiceFromProto(memoryv1.MemoryImportChoice(999)); err == nil {
		t.Fatal("expected error for unknown MemoryImportChoice")
	}
}

func TestWorkItemsProtoEnumMappers(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		s app.WorkItemStatusCategory
		p workitemsv1.WorkItemStatusCategory
	}{
		{app.WorkItemStatusTodo, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_TODO},
		{app.WorkItemStatusInProgress, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_IN_PROGRESS},
		{app.WorkItemStatusDone, workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_DONE},
	} {
		if got := workItemStatusCategoryToProto(tc.s); got != tc.p {
			t.Fatalf("statusToProto(%q) = %v", tc.s, got)
		}
		if got, err := workItemStatusCategoryFromProto(tc.p, false); err != nil || got != tc.s {
			t.Fatalf("statusFromProto(%v) = (%q, %v)", tc.p, got, err)
		}
	}
	if _, err := workItemStatusCategoryFromProto(workitemsv1.WorkItemStatusCategory_WORK_ITEM_STATUS_CATEGORY_UNSPECIFIED, false); err == nil {
		t.Fatal("expected error when allowEmpty=false")
	}
	if _, err := workItemStatusCategoryFromProto(workitemsv1.WorkItemStatusCategory(999), true); err == nil {
		t.Fatal("expected error for unknown status_category")
	}
	if got := workItemSnapshotSourceToProto(app.WorkItemSourceOAuth); got != workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_OAUTH {
		t.Fatalf("snapshotSource OAuth = %v", got)
	}
	if got := workItemSnapshotSourceToProto(app.WorkItemSourceTranscript); got != workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_TRANSCRIPT {
		t.Fatalf("snapshotSource Transcript = %v", got)
	}
	if got := workItemSnapshotSourceToProto("other"); got != workitemsv1.WorkItemSnapshotSource_WORK_ITEM_SNAPSHOT_SOURCE_UNSPECIFIED {
		t.Fatalf("snapshotSource other = %v", got)
	}
	for _, s := range []app.WorkItemPRReaderState{app.WorkItemPRReaderStateOK, app.WorkItemPRReaderStateGHMissing, app.WorkItemPRReaderStateGHLoggedOut, "other"} {
		_ = workItemPRReaderStateToProto(s)
	}
	for _, ci := range []app.WorkItemCombinedCI{app.WorkItemCombinedCINone, app.WorkItemCombinedCISuccess, app.WorkItemCombinedCIPending, app.WorkItemCombinedCIFailure, "other"} {
		_ = workItemCombinedCIToProto(ci)
	}
}

// TestProtoTeamViewCarriesTheRepositoryChoices pins the picker data of the
// proposal card (FUG-220): the requirement flag and the names reach the wire.
func TestProtoTeamViewCarriesTheRepositoryChoices(t *testing.T) {
	t.Parallel()
	got := protoTeamView(&app.TeamView{RepoRequired: true, Repos: []string{"svc-a", "svc-b"}})
	if !got.GetRepoRequired() || len(got.GetRepos()) != 2 || got.GetRepos()[1] != "svc-b" {
		t.Fatalf("repo choices = %v (required %v), want svc-a, svc-b", got.GetRepos(), got.GetRepoRequired())
	}
	if none := protoTeamView(&app.TeamView{}); none.GetRepoRequired() || len(none.GetRepos()) != 0 {
		t.Fatalf("empty view carries choices: %+v", none)
	}
}
