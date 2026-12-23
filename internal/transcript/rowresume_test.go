package transcript

import (
	"strings"
	"testing"
)

const resumedRun = "sub-old"

func resumeCall(id, target string) RowItem {
	return RowItem{
		ID: id, TurnID: "t2", Kind: ToolCall, Sequence: 9, Revision: 1,
		Meta: RowMeta{Tool: "SendMessage", Status: statusSucceeded, Resumes: target},
		View: RowView{Input: `{"to":"agent","message":"go on"}`},
	}
}

func TestAResumeRowNamesItsRunAndItsState(t *testing.T) {
	t.Parallel()
	run := subagentItem(resumedRun, 1, func(item *RowItem) {
		item.Meta = RowMeta{Status: statusRunning, Background: true, StepCount: 3}
		item.View.Input = "scan\nthe " + strings.Repeat("repo ", 40)
	})
	options := &ProjectOptions{Resumed: map[string]RowItem{resumedRun: run}}
	spec := Project([]RowItem{resumeCall("send", resumedRun)}, options).Specs["send"]
	if spec.ResumedRunID != resumedRun || spec.Label != labelResumedSubagent || spec.StatusLine != "In background · 3 steps" {
		t.Fatalf("spec = %+v", spec)
	}
	if n := len([]rune(spec.Object)); n != resumedTitleCap || strings.Contains(spec.Object, "\n") {
		t.Fatalf("object has %d runes (%q), want one line of %d", n, spec.Object, resumedTitleCap)
	}
	// A run inside the window is read from the window.
	inside := Project([]RowItem{run, resumeCall("send", resumedRun)}, &ProjectOptions{}).Specs["send"]
	if inside.ResumedRunID != resumedRun {
		t.Fatalf("spec inside the window = %+v", inside)
	}
}

func TestAResumeRowWithoutItsRunStaysAPlainCall(t *testing.T) {
	t.Parallel()
	notARun := RowItem{ID: resumedRun, Kind: ToolCall, Meta: RowMeta{Tool: toolBash}}
	for name, outside := range map[string]map[string]RowItem{"missing": nil, "not a subagent": {resumedRun: notARun}} {
		spec := Project([]RowItem{resumeCall("send", resumedRun)}, &ProjectOptions{Resumed: outside}).Specs["send"]
		if spec.ResumedRunID != "" || spec.Label == labelResumedSubagent {
			t.Errorf("%s: spec = %+v, want the plain call", name, spec)
		}
	}
}
