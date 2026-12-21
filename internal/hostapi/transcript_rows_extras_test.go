package hostapi

import (
	"testing"

	"github.com/google/go-cmp/cmp"
	"google.golang.org/protobuf/testing/protocmp"

	"github.com/syurodev/fugue/internal/app"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
)

const pillWord = "pill word"

func TestProtoRowSpecMapsThePlan(t *testing.T) {
	t.Parallel()
	var spec app.TranscriptRowSpec
	plan := alloc(&spec.Detail.Plan)
	plan.Title, plan.Omitted, plan.Note, plan.Locked, plan.LockedLabel = "Plan", 3, "Showing the first 100 of 103 steps.", true, pillWord
	step := push(&plan.Steps)
	step.Text, step.State, step.StateLabel = "write it", "in_progress", "in progress"
	got := protoRowSpec(&spec).GetPlan()
	want := &transcriptv1.TranscriptPlanRow{
		Title: "Plan", Omitted: 3, Note: "Showing the first 100 of 103 steps.", Locked: true, LockedLabel: pillWord,
		Steps: []*transcriptv1.TranscriptPlanStep{{Text: "write it", State: "in_progress", StateLabel: "in progress"}},
	}
	if diff := cmp.Diff(want, got, protocmp.Transform()); diff != "" {
		t.Errorf("plan mapping mismatch (-want +got):\n%s", diff)
	}
}

func TestProtoRowSpecMapsTheNoticeOriginAndChips(t *testing.T) {
	t.Parallel()
	spec := app.TranscriptRowSpec{OriginLabel: "From lead"}
	notice := alloc(&spec.Detail.Notice)
	notice.Level, notice.Text, notice.Count, notice.CountLabel = "warning", "Unsupported event: x", 4, "×4"
	notice.Stop, notice.StopLabel, notice.Locked, notice.LockedLabel = true, "Stop", true, pillWord
	chip := push(&spec.Chips)
	chip.Kind, chip.Label, chip.Tooltip = "worker", "agy worker 3f2a9c1b", "agy worker full"
	out := protoRowSpec(&spec)
	if out.OriginLabel != "From lead" {
		t.Errorf("origin label = %q", out.OriginLabel)
	}
	wantChips := []*transcriptv1.TranscriptRowChip{{Kind: "worker", Label: "agy worker 3f2a9c1b", Tooltip: "agy worker full"}}
	if diff := cmp.Diff(wantChips, out.Chips, protocmp.Transform()); diff != "" {
		t.Errorf("chips mismatch (-want +got):\n%s", diff)
	}
	wantNotice := &transcriptv1.TranscriptNoticeRow{
		Level: "warning", Text: "Unsupported event: x", Count: 4, CountLabel: "×4", Stop: true, StopLabel: "Stop", Locked: true, LockedLabel: pillWord,
	}
	if diff := cmp.Diff(wantNotice, out.GetNotice(), protocmp.Transform()); diff != "" {
		t.Errorf("notice mismatch (-want +got):\n%s", diff)
	}
}

func TestProtoRowRecordMapsTheNestedLine(t *testing.T) {
	t.Parallel()
	row := app.TranscriptRow{Key: "work:s1", Group: &app.TranscriptRowGroup{Entries: []app.TranscriptRowGroupEntry{
		{Key: "s1", ItemID: "s1", Children: []string{"c1", "c2"}, NestedLabel: "2 nested actions", NestedOpenByDefault: true},
	}}}
	entry := protoRowRecord(&row).Group.Entries[0]
	if entry.NestedLabel != "2 nested actions" || !entry.NestedOpenByDefault {
		t.Errorf("entry = %+v", entry)
	}
}
