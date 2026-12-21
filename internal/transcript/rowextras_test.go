package transcript

import (
	"strconv"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/google/go-cmp/cmp"
)

const (
	swarmCommand = "swarm"
	shortStep    = "a short step"
)

const workerUUID = "3F2A9C1B-7d4e-4b8a-9c11-0123456789ab"

func planItem(current int64, steps ...string) RowItem {
	return RowItem{ID: "p1", TurnID: "t1", Kind: Plan, Sequence: 1, Meta: RowMeta{CurrentStep: current}, View: RowView{Steps: steps, Title: VerbPlan}}
}

func planSteps(t *testing.T, item *RowItem) *PlanSummary {
	t.Helper()
	spec := InspectRow(item)
	spec.fillDetail(item, "")
	if spec.Detail.Plan == nil {
		t.Fatal("a plan carries a plan detail")
	}
	return spec.Detail.Plan
}

func TestPlanStepsReadThePrefixThenTheCurrentStep(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		item    RowItem
		want    []string
		wantTxt []string
	}{
		{
			"agy prefixes", planItem(1, "[completed] write the test", "[in_progress] write the code", "[pending] ship"),
			[]string{StepCompleted, StepInProgress, StepPending},
			[]string{"write the test", "write the code", "ship"},
		},
		{"done prefix", planItem(0, "[done] one", "two"), []string{StepCompleted, StepPending}, []string{"one", "two"}},
		{"codex current step", planItem(2, "a", "b", "c"), []string{StepCompleted, StepInProgress, StepPending}, []string{"a", "b", "c"}},
		{"claude todo without a current step", planItem(0, "a", "b"), []string{StepPending, StepPending}, []string{"a", "b"}},
		{"prefix wins over the current step", planItem(3, "[pending] a", "b"), []string{StepPending, StepCompleted}, []string{"a", "b"}},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			var states, texts []string
			for _, step := range planSteps(t, &tc.item).Steps {
				states, texts = append(states, step.State), append(texts, step.Text)
			}
			if diff := cmp.Diff(tc.want, states); diff != "" {
				t.Errorf("states mismatch (-want +got):\n%s", diff)
			}
			if diff := cmp.Diff(tc.wantTxt, texts); diff != "" {
				t.Errorf("texts mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

func TestPlanStepsWordTheStateAndFallBackToTheText(t *testing.T) {
	t.Parallel()
	item := planItem(2, "a", "b", "c")
	labels := make([]string, 0, 3)
	for _, step := range planSteps(t, &item).Steps {
		labels = append(labels, step.StateLabel)
	}
	if diff := cmp.Diff([]string{"done", "in progress", "pending"}, labels); diff != "" {
		t.Errorf("labels mismatch (-want +got):\n%s", diff)
	}
	fromText := RowItem{ID: "p2", Kind: Plan, View: RowView{Text: "first\nsecond\n"}}
	if got := planSteps(t, &fromText); len(got.Steps) != 2 || got.Steps[1].Text != "second" || got.Title != "Plan" {
		t.Errorf("a plan without a step list reads its text lines: %+v", got)
	}
}

func TestPlanStepsAreCappedWithANote(t *testing.T) {
	t.Parallel()
	steps := make([]string, PlanStepCap+7)
	for i := range steps {
		steps[i] = "step " + strconv.Itoa(i)
	}
	item := planItem(0, steps...)
	got := planSteps(t, &item)
	if len(got.Steps) != PlanStepCap || got.Omitted != 7 || got.Note != "Showing the first 100 of 107 steps." {
		t.Errorf("cap: %d steps, omitted %d, note %q", len(got.Steps), got.Omitted, got.Note)
	}
	exact := planItem(0, steps[:PlanStepCap]...)
	if got := planSteps(t, &exact); got.Omitted != 0 || got.Note != "" {
		t.Errorf("a plan at the cap has no note: %+v", got)
	}
}

func noticeItem(code, level, text string) RowItem {
	return RowItem{ID: "n1", TurnID: "t1", Kind: Notice, Sequence: 1, Meta: RowMeta{Code: code, Level: level}, View: RowView{Text: text}}
}

func noticeOf(t *testing.T, item *RowItem) *NoticeSummary {
	t.Helper()
	spec := InspectRow(item)
	spec.fillDetail(item, "claude")
	if spec.Detail.Notice == nil {
		t.Fatalf("a plain notice carries a notice detail: %+v", spec.Detail)
	}
	return spec.Detail.Notice
}

func TestNoticeLevelsTextAndRepeatCount(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name string
		item RowItem
		want NoticeSummary
	}{
		{"info", noticeItem("status", "info", "Model changed"), NoticeSummary{Level: NoticeInfo, Text: "Model changed"}},
		{"warning", noticeItem("rate", "warning", "Slow down"), NoticeSummary{Level: NoticeWarning, Text: "Slow down"}},
		{"error is danger", noticeItem("boom", "error", "It broke"), NoticeSummary{Level: NoticeDanger, Text: "It broke"}},
		{"empty text falls back to the code", noticeItem("mystery", "", ""), NoticeSummary{Level: NoticeInfo, Text: "mystery"}},
		{"empty everything", noticeItem("", "", ""), NoticeSummary{Level: NoticeInfo, Text: "Notice"}},
		{
			"unsupported repeated", noticeItem("unsupported_event", "warning", "item/foo/bar ×12"),
			NoticeSummary{Level: NoticeWarning, Text: "Unsupported event: item/foo/bar", Count: 12, CountLabel: "×12"},
		},
		{
			"unsupported once", noticeItem("unsupported_event", "info", "item/foo"),
			NoticeSummary{Level: NoticeInfo, Text: "Unsupported event: item/foo"},
		},
		{
			"stuck answer", noticeItem("answer_unacknowledged", "info", "Claude did not take your answer."),
			NoticeSummary{Level: NoticeWarning, Text: "Claude did not take your answer.", Stop: true, StopLabel: labelStop},
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if diff := cmp.Diff(tc.want, *noticeOf(t, &tc.item)); diff != "" {
				t.Errorf("notice mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

func TestQuietNoticesKeepTheirOwnDetail(t *testing.T) {
	t.Parallel()
	for _, code := range []string{"vendor_exit", codeChangeDone, codeCompacted, codeCompactFailed} {
		item := noticeItem(code, "info", "text")
		spec := InspectRow(&item)
		spec.fillDetail(&item, "claude")
		if spec.Detail.Notice != nil {
			t.Errorf("%s reads through its own summary, not a plain notice", code)
		}
	}
}

func TestLockedPlanAndNoticeCarryNoContent(t *testing.T) {
	t.Parallel()
	plan := planItem(1, "secret step")
	plan.Locked, plan.View = true, RowView{}
	if got := planSteps(t, &plan); len(got.Steps) != 0 || !got.Locked || got.LockedLabel != labelLocked {
		t.Errorf("a locked plan = %+v", got)
	}
	// Even a view that slipped through under a lock never reaches the row.
	leaky := planItem(1, "secret step")
	leaky.Locked = true
	if got := planSteps(t, &leaky); len(got.Steps) != 0 || got.Note != "" {
		t.Errorf("a locked plan leaked: %+v", got)
	}
}

func TestLockedNoticeCarriesNoContent(t *testing.T) {
	t.Parallel()
	notice := noticeItem("unsupported_event", "warning", "secret/event ×3")
	notice.Locked = true
	got := noticeOf(t, &notice)
	if got.Text != "" || got.Count != 0 || got.CountLabel != "" || !got.Locked || got.LockedLabel != labelLocked || got.Level != NoticeWarning {
		t.Errorf("a locked notice = %+v", got)
	}
	stuck := noticeItem("answer_unacknowledged", "", "secret")
	stuck.Locked = true
	if got := noticeOf(t, &stuck); got.Text != "" || !got.Stop {
		t.Errorf("a locked stuck-answer notice keeps its Stop and hides its text: %+v", got)
	}
}

func userItem(origin, turnOrigin, text string) RowItem {
	return RowItem{ID: "u1", TurnID: "t1", Kind: UserMessage, Sequence: 1, TurnOrigin: turnOrigin, Meta: RowMeta{Origin: origin}, View: RowView{Text: text}}
}

func TestOriginLabelOfAUserMessage(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name, origin, turn, want string
	}{
		{"lead", "lead", originFugue, "From lead"},
		{"app injected", originFugue, "", "Fugue"},
		{"the user's own", RowUser, originFugue, ""},
		{"turn origin when the item has none", "", originFugue, "Fugue"},
		{"vendor turn", "", "vendor", ""},
		{"nothing", "", "", ""},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := userItem(tc.origin, tc.turn, "hi")
			if got := originLabel(&item); got != tc.want {
				t.Errorf("label = %q, want %q", got, tc.want)
			}
		})
	}
	assistant := userItem("lead", "", "hi")
	assistant.Kind = AssistantMessage
	if got := originLabel(&assistant); got != "" {
		t.Errorf("only a user message has an origin header, got %q", got)
	}
}

func TestWorkerChipOfAToolRow(t *testing.T) {
	t.Parallel()
	options := &ProjectOptions{}
	tool := RowItem{ID: "w1", Kind: ToolCall, Meta: RowMeta{Tool: "bash", WorkerID: workerUUID}}
	want := []RowChip{{Kind: ChipWorker, Label: "agy worker 3f2a9c1b", Tooltip: "agy worker 3f2a9c1b-7d4e-4b8a-9c11-0123456789ab"}}
	if diff := cmp.Diff(want, rowChips(&tool, options)); diff != "" {
		t.Errorf("worker chip mismatch (-want +got):\n%s", diff)
	}
	for _, bad := range []string{"", "not-a-uuid", workerUUID + "x", "3f2a9c1b_7d4e-4b8a-9c11-0123456789ab", "zf2a9c1b-7d4e-4b8a-9c11-0123456789ab"} {
		tool.Meta.WorkerID = bad
		if chips := rowChips(&tool, options); len(chips) != 0 {
			t.Errorf("worker id %q gets no chip, got %+v", bad, chips)
		}
	}
}

func TestQuotaHeavyChipOfAnAgyPrompt(t *testing.T) {
	t.Parallel()
	commands := []string{swarmCommand, "teamwork", "run-workflow"}
	tests := []struct {
		name, text   string
		commands     []string
		locked, want bool
	}{
		{swarmCommand, "/swarm build it", commands, false, true},
		{"leading whitespace and newline", "  \n/teamwork\nplan", commands, false, true},
		{"command alone", "/run-workflow", commands, false, true},
		{"prefix of another command", "/swarmish go", commands, false, false},
		{"later in the prompt", "please /swarm", commands, false, false},
		{"plain text", swarmCommand, commands, false, false},
		{"another vendor has no commands", "/swarm x", nil, false, false},
		{labelLocked, "/swarm x", commands, true, false},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			item := userItem(RowUser, "", tc.text)
			item.Locked = tc.locked
			chips := rowChips(&item, &ProjectOptions{MultiAgentCommands: tc.commands})
			if got := len(chips) == 1 && chips[0].Kind == ChipQuotaHeavy && chips[0].Label == "Quota heavy" && strings.Contains(chips[0].Tooltip, "agy quota"); got != tc.want {
				t.Errorf("chips = %+v, want chip %v", chips, tc.want)
			}
		})
	}
}

func TestProjectCarriesTheExtrasAndTheNestedLine(t *testing.T) {
	t.Parallel()
	user := userItem("lead", originFugue, "/swarm go")
	parent := subagentItem("s1", 2, func(i *RowItem) { i.Meta.Status = statusRunning })
	child := childOf("c1", ToolCall, 3, "s1", func(i *RowItem) { i.Meta.Tool, i.Meta.WorkerID = toolBash, workerUUID })
	projection := Project([]RowItem{user, parent, child}, &ProjectOptions{MultiAgentCommands: []string{swarmCommand}})
	if spec := projection.Specs["u1"]; spec.OriginLabel != "From lead" || len(spec.Chips) != 1 || spec.Chips[0].Kind != ChipQuotaHeavy {
		t.Errorf("user spec = %+v", spec)
	}
	if spec := projection.Specs["c1"]; len(spec.Chips) != 1 || spec.Chips[0].Kind != ChipWorker {
		t.Errorf("tool spec chips = %+v", spec.Chips)
	}
}

func TestNestedLineOfASubagentEntry(t *testing.T) {
	t.Parallel()
	parent := subagentItem("s1", 2, func(i *RowItem) { i.Meta.Status = statusRunning })
	child := childOf("c1", ToolCall, 3, "s1", func(i *RowItem) { i.Meta.Tool = toolBash })
	projection := Project([]RowItem{parent, child}, &ProjectOptions{})
	var entry *GroupEntry
	for i := range projection.Rows {
		if group := projection.Rows[i].Group; group != nil {
			entry = &group.Entries[0]
		}
	}
	if entry == nil || entry.NestedLabel != "1 nested action" || !entry.NestedOpenByDefault {
		t.Fatalf("running subagent entry = %+v", entry)
	}
	if projection.Specs["s1"].Tally != 1 {
		t.Errorf("the step badge already counts the nested actions: %+v", projection.Specs["s1"])
	}
	parent.Meta.Status = statusSucceeded
	done := Project([]RowItem{parent, child}, &ProjectOptions{})
	for i := range done.Rows {
		if group := done.Rows[i].Group; group != nil && (group.Entries[0].NestedLabel == "" || group.Entries[0].NestedOpenByDefault) {
			t.Errorf("a finished subagent's nested actions are closed: %+v", group.Entries[0])
		}
	}
}

func TestNestedLabelWordsTheCount(t *testing.T) {
	t.Parallel()
	if got := nestedLabel(1); got != "1 nested action" {
		t.Errorf("one = %q", got)
	}
	if got := nestedLabel(3); got != "3 nested actions" {
		t.Errorf("three = %q", got)
	}
}

func TestWorkerChipIsOnToolCallsOnly(t *testing.T) {
	t.Parallel()
	item := RowItem{ID: "w2", Kind: AssistantMessage, Meta: RowMeta{WorkerID: workerUUID}}
	if chips := rowChips(&item, &ProjectOptions{}); len(chips) != 0 {
		t.Errorf("a message gets no worker chip: %+v", chips)
	}
}

func TestPlanStepAndNoticeTextAreBounded(t *testing.T) {
	t.Parallel()
	long := strings.Repeat("é", PlanStepTextCap) // two bytes each: the cut must keep whole characters
	item := planItem(0, long)
	step := planSteps(t, &item).Steps[0].Text
	if len(step) > PlanStepTextCap+len("…") || !strings.HasSuffix(step, "…") || !utf8.ValidString(step) {
		t.Errorf("step is %d bytes, valid %v", len(step), utf8.ValidString(step))
	}
	short := planItem(0, shortStep)
	if got := planSteps(t, &short).Steps[0].Text; got != shortStep {
		t.Errorf("a short step is kept: %q", got)
	}
	notice := noticeItem("status", "info", strings.Repeat("x", NoticeTextCap*2))
	text := noticeOf(t, &notice).Text
	if len(text) != NoticeTextCap+len("…") || !strings.HasSuffix(text, "…") {
		t.Errorf("notice is %d bytes", len(text))
	}
}

func TestUnsupportedCountIsBoundedAndRebuilt(t *testing.T) {
	t.Parallel()
	huge := noticeItem("unsupported_event", "info", "item/foo ×"+strings.Repeat("9", 30))
	if got := noticeOf(t, &huge); got.Count != 0 || got.CountLabel != "" {
		t.Errorf("a count with too many digits is no count: %+v", got)
	}
	padded := noticeItem("unsupported_event", "info", "item/foo ×007")
	if got := noticeOf(t, &padded); got.Count != 7 || got.CountLabel != "×7" || got.Text != "Unsupported event: item/foo" {
		t.Errorf("label is built from the number: %+v", got)
	}
}

func TestNestedActionsStayClosedWhileWaiting(t *testing.T) {
	t.Parallel()
	for status, want := range map[string]bool{statusRunning: true, statusPending: true, statusWaiting: false, statusSucceeded: false} {
		parent := subagentItem("s1", 2, func(i *RowItem) { i.Meta.Status = status })
		child := childOf("c1", ToolCall, 3, "s1", func(i *RowItem) { i.Meta.Tool = toolBash })
		projection := Project([]RowItem{parent, child}, &ProjectOptions{})
		for i := range projection.Rows {
			if group := projection.Rows[i].Group; group != nil && group.Entries[0].NestedOpenByDefault != want {
				t.Errorf("status %s: open by default = %v, want %v", status, !want, want)
			}
		}
	}
}
