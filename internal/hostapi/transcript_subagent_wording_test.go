package hostapi

import (
	"reflect"
	"testing"

	"github.com/syurodev/fugue/internal/app"
)

// FUG-548: the subagent responses carry the host's paging facts, wording and control facts as they are.

func TestSubagentRowsResponseCarriesPagingAndWording(t *testing.T) {
	t.Parallel()
	out := protoSubagentRows(&app.TranscriptRowsResult{HasMore: true, NextBefore: 42})
	if !out.HasMore || out.NextBeforeSequence != 42 {
		t.Fatalf("paging = %v %d", out.HasMore, out.NextBeforeSequence)
	}
	assertWordingFilled(t, out.Wording)
	if done := protoSubagentRows(&app.TranscriptRowsResult{}); done.HasMore || done.NextBeforeSequence != 0 {
		t.Fatalf("the last page says nothing is left: %+v", done)
	}
}

func assertWordingFilled(t *testing.T, wording any) {
	t.Helper()
	value := reflect.ValueOf(wording)
	if value.IsNil() {
		t.Fatal("no wording")
	}
	fields := value.Elem()
	for i := range fields.NumField() {
		if field := fields.Type().Field(i); field.IsExported() && fields.Field(i).String() == "" {
			t.Errorf("wording %s is empty", field.Name)
		}
	}
}

func TestSubagentRunAndRowSpecCarryLabelsAndControlFacts(t *testing.T) {
	t.Parallel()
	active := &app.TranscriptSubagentRun{PhaseLabel: "Running"}
	now := alloc(&active.Now)
	now.Mode, now.More, now.MoreLabel = "step", 2, "+2 running"
	if run := protoSubagentRun(active); run.PhaseLabel != "Running" || run.Now.GetMoreLabel() != "+2 running" {
		t.Fatalf("run = %+v", run)
	}
	spec := protoRowSpec(&app.TranscriptRowSpec{Running: true, TaskID: "task-1", CanStop: true, CanBackground: true})
	if spec.TaskId != "task-1" || !spec.CanStop || !spec.CanBackground {
		t.Fatalf("spec = %+v", spec)
	}
	if idle := protoRowSpec(&app.TranscriptRowSpec{}); idle.TaskId != "" || idle.CanStop || idle.CanBackground {
		t.Fatalf("an idle row has no control facts: %+v", idle)
	}
}
