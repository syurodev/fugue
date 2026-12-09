package claude

// FUG-238: Agent calls, background launch receipts and the task frames of
// Claude 2.1.339, replayed from frames the real CLI wrote.

import (
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

const (
	fixtureBGToolUse = "toolu_fixture01"
	fixtureFGToolUse = "toolu_fixture02"
	fixtureBGTask    = "agentfixture01"
	fixtureFGTask    = "agentfixture02"
	fixtureTool      = "Bash"
	fgSummary        = "I ran `echo hi` and it printed `hi`. I stopped there as requested."
)

// Line indexes of claude-2.1.339-subagents.jsonl.
const (
	lineBGToolUse = iota
	lineBGStarted
	lineBGReceipt
	lineFGToolUse
	lineFGStarted
	lineBGNested
	lineBGProgress
	lineFGProgress
	lineFGNestedAssistant
	lineFGNestedUser
	lineBGNestedUser
	lineFGUpdated
	lineFGNotification
	lineFGResult
	lineBGUpdated
	lineBGNotification
	lineRosterEmpty
)

// replaySubagents drives the fixture the way the actor does and returns one
// observation per line.
func replaySubagents(t *testing.T, name string) (*Normalizer, []Observation) {
	t.Helper()
	n := NewNormalizer("session-1")
	n.BeginTurn("turn-1")
	lines := readFixture(t, name)
	out := make([]Observation, 0, len(lines))
	for _, line := range lines {
		out = append(out, feed(t, n, string(line)))
	}
	return n, out
}

func subagentMeta(t *testing.T, item *transcript.Item) transcript.SubagentMetadata {
	t.Helper()
	return metaOf[transcript.SubagentMetadata](t, item.Metadata)
}

func oneUpdate(t *testing.T, obs *Observation) transcript.Item {
	t.Helper()
	if len(obs.Records) != 0 || len(obs.Updates) != 1 {
		t.Fatalf("want one update and no record, got %d records and %d updates", len(obs.Records), len(obs.Updates))
	}
	return obs.Updates[0].After
}

func TestAgentCallsBecomeSubagentItems(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagents.jsonl")
	bg, fg := oneRecord(t, &obs[lineBGToolUse]), oneRecord(t, &obs[lineFGToolUse])
	if bg.Kind != transcript.Subagent || fg.Kind != transcript.Subagent {
		t.Fatalf("kinds = %s, %s, want subagent for both", bg.Kind, fg.Kind)
	}
	if got := contentOf[transcript.SubagentContent](t, bg.Content); got.Name != "general-purpose" || got.Description != "bg echo" || got.Result != "" {
		t.Fatalf("background content = %+v", got)
	}
	if meta := subagentMeta(t, &bg); !meta.Background || meta.Status != toolPending {
		t.Fatalf("background metadata = %+v, want pending and background from the input", meta)
	}
	if meta := subagentMeta(t, &fg); meta.Background || meta.Status != toolPending {
		t.Fatalf("foreground metadata = %+v, want pending and not background", meta)
	}
}

func TestBackgroundLaunchReceiptIsNotTheResult(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagents.jsonl")
	started := oneUpdate(t, &obs[lineBGStarted])
	if meta := subagentMeta(t, &started); meta.Status != subagentRunning || !meta.Background || meta.TaskID != fixtureBGTask {
		t.Fatalf("started metadata = %+v, want running in background with the task id", meta)
	}
	if obs[lineBGStarted].Activity == nil || obs[lineBGStarted].Activity.BackgroundAgents != 1 {
		t.Fatalf("started activity = %+v, want one background agent", obs[lineBGStarted].Activity)
	}
	if got := obs[lineBGReceipt]; len(got.Updates) != 0 || len(got.Records) != 0 {
		t.Fatalf("the launch receipt changed the transcript: %+v", got)
	}
}

// The CLI can run an Agent call in the background without the input asking for
// it, and nothing orders the receipt before or after task_started. The receipt
// is recognised by its own tool_use_result: the item keeps running as a
// background subagent, nothing of the receipt is copied, and the notification
// settles it.
func TestLaunchReceiptBeforeTaskStartedKeepsTheSubagentRunning(t *testing.T) {
	t.Parallel()
	lines := readFixture(t, "claude-2.1.339-subagents.jsonl")
	n := NewNormalizer("session-1")
	n.BeginTurn("turn-1")
	call := strings.Replace(string(lines[lineBGToolUse]), `,"run_in_background":true`, "", 1)
	if call == string(lines[lineBGToolUse]) {
		t.Fatal("the fixture input no longer carries run_in_background")
	}
	if meta := subagentMeta(t, ptr(oneRecord(t, feedRef(t, n, call)))); meta.Background {
		t.Fatalf("metadata = %+v, want the input alone not to mark it background", meta)
	}
	assertReceiptKeepsItRunning(t, feedRef(t, n, string(lines[lineBGReceipt])))

	started := oneUpdate(t, ptr(feed(t, n, string(lines[lineBGStarted]))))
	if meta := subagentMeta(t, &started); meta.TaskID != fixtureBGTask || meta.Status != subagentRunning || !meta.Background {
		t.Fatalf("after task_started = %+v", meta)
	}
	done := oneUpdate(t, ptr(feed(t, n, string(lines[lineBGNotification]))))
	if meta := subagentMeta(t, &done); meta.Status != toolSucceeded || !meta.Background {
		t.Fatalf("after the notification = %+v", meta)
	}
	if got := contentOf[transcript.SubagentContent](t, done.Content).Result; strings.Contains(got, fixtureBGTask) || strings.Contains(got, "/scratch") {
		t.Fatalf("result = %q, want the report and none of the receipt", got)
	}
}

func assertReceiptKeepsItRunning(t *testing.T, receipt *Observation) {
	t.Helper()
	launched := oneUpdate(t, receipt)
	if meta := subagentMeta(t, &launched); meta.Status != subagentRunning || !meta.Background {
		t.Fatalf("after the receipt = %+v, want running in background", meta)
	}
	if got := contentOf[transcript.SubagentContent](t, launched.Content).Result; got != "" {
		t.Fatalf("result = %q, want the receipt text left out", got)
	}
	if receipt.Activity == nil || receipt.Activity.BackgroundAgents != 1 {
		t.Fatalf("receipt activity = %+v, want one background agent", receipt.Activity)
	}
}

// A tool_use_result that is a plain string (a failed call) is not a receipt and
// must not break the frame.
func TestToolResultWithAStringToolUseResultStillFailsTheSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Agent", `{"description":"d"}`))
	failed := oneUpdate(t, feedRef(t, n, `{"type":"user","uuid":"u-r","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"boom","is_error":true}]},"tool_use_result":"Error: boom"}`))
	if meta := subagentMeta(t, &failed); meta.Status != toolFailed {
		t.Fatalf("status = %s, want failed", meta.Status)
	}
}

func ptr[T any](v T) *T { return &v }

func TestForegroundSubagentRunsThenFinishesFromItsNotification(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagents.jsonl")
	started := oneUpdate(t, &obs[lineFGStarted])
	if meta := subagentMeta(t, &started); meta.Status != subagentRunning || meta.Background || meta.TaskID != fixtureFGTask {
		t.Fatalf("foreground started metadata = %+v", meta)
	}
	progress := oneUpdate(t, &obs[lineFGProgress])
	if meta := subagentMeta(t, &progress); meta.Steps != 1 || meta.ToolName != fixtureTool || meta.Duration.Milliseconds() != 1178 {
		t.Fatalf("progress metadata = %+v, want 1 step by Bash after 1178 ms", meta)
	}
	done := oneUpdate(t, &obs[lineFGNotification])
	meta := subagentMeta(t, &done)
	if meta.Status != toolSucceeded || contentOf[transcript.SubagentContent](t, done.Content).Result != fgSummary {
		t.Fatalf("notification result = %+v / %+v", meta, done.Content)
	}
	if got := obs[lineFGResult]; len(got.Updates) != 0 {
		t.Fatalf("the tool result after the notification rewrote the finished subagent: %+v", got.Updates)
	}
}

func TestBackgroundSubagentFinishesAndTheLiveCountDrops(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagents.jsonl")
	done := oneUpdate(t, &obs[lineBGNotification])
	if meta := subagentMeta(t, &done); meta.Status != toolSucceeded || !meta.Background || meta.Steps != 1 {
		t.Fatalf("background end metadata = %+v", meta)
	}
	if a := obs[lineBGNotification].Activity; a == nil || a.BackgroundAgents != 0 {
		t.Fatalf("end activity = %+v, want no background agent", a)
	}
	for _, line := range []int{lineFGUpdated, lineBGUpdated, lineRosterEmpty} {
		if got := obs[line]; len(got.Updates) != 0 || len(got.Records) != 0 {
			t.Fatalf("line %d: a silent frame changed the transcript: %+v", line, got)
		}
	}
}

func TestNestedFramesCountUnderTheirOwnSubagent(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagents.jsonl")
	for line, want := range map[int]string{lineBGNested: fixtureBGToolUse, lineFGNestedAssistant: fixtureFGToolUse} {
		got := obs[line].Subagent
		if got == nil || got.ParentItemID != want || got.Events != 1 {
			t.Fatalf("line %d: tally = %+v, want one event under %s", line, got, want)
		}
	}
}

func TestStoppedBackgroundSubagentIsCancelled(t *testing.T) {
	t.Parallel()
	_, obs := replaySubagents(t, "claude-2.1.339-subagent-stop.jsonl")
	done := oneUpdate(t, &obs[4])
	if meta := subagentMeta(t, &done); meta.Status != subagentCancelled || !meta.Background {
		t.Fatalf("stopped metadata = %+v, want cancelled", meta)
	}
}

func TestFailedNotificationFailsTheSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	lines := readFixture(t, "claude-2.1.339-subagent-stop.jsonl")
	for _, line := range lines[:3] {
		feedLine(t, n, string(line))
	}
	failed := strings.Replace(string(lines[4]), `"status":"stopped"`, `"status":"failed"`, 1)
	done := oneUpdate(t, feedRef(t, n, failed))
	if meta := subagentMeta(t, &done); meta.Status != toolFailed {
		t.Fatalf("status = %s, want failed", meta.Status)
	}
}

func progressLine(toolUseID string, steps, millis int) string {
	return `{"type":"system","subtype":"task_progress","task_id":"task-1","tool_use_id":"` + toolUseID +
		`","last_tool_name":"Read","usage":{"tool_uses":` + strconv.Itoa(steps) + `,"duration_ms":` + strconv.Itoa(millis) + `}}`
}

// Progress becomes a revision at most once per interval of the vendor's own
// duration counter; the first tick and any later one past the interval pass.
func TestProgressRevisionsAreThrottled(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Agent", `{"subagent_type":"general-purpose","description":"d","run_in_background":true}`))
	feedLine(t, n, `{"type":"system","subtype":"task_started","task_id":"task-1","tool_use_id":"t1","is_backgrounded":true}`)
	ticks := []struct{ steps, millis int }{{1, 1000}, {2, 2000}, {3, 5999}, {4, 6000}, {5, 7000}, {6, 11000}}
	counts := make([]int, 0, len(ticks))
	for _, tick := range ticks {
		obs := feed(t, n, progressLine("t1", tick.steps, tick.millis))
		counts = append(counts, len(obs.Updates))
	}
	if want := []int{1, 0, 0, 1, 0, 1}; !slices.Equal(counts, want) {
		t.Fatalf("revisions per tick = %v, want %v", counts, want)
	}
}

// A background subagent that ends after its turn did updates the item of the
// earlier turn and opens no turn of its own.
func TestBackgroundSubagentEndingAfterItsTurnUpdatesItsItem(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	call := oneRecord(t, feedRef(t, n, toolUseLine("t1", "Agent", `{"description":"d","run_in_background":true}`)))
	feedLine(t, n, `{"type":"system","subtype":"task_started","task_id":"task-1","tool_use_id":"t1","is_backgrounded":true}`)
	end := feed(t, n, unsolicitedResult)
	// The count did not change at the turn's end, so no activity is reported
	// and the one live before stays in force.
	if end.TurnEnd == nil || end.Activity != nil || n.activity.BackgroundAgents != 1 {
		t.Fatalf("turn end = %+v / activity = %+v, want the background agent kept live", end.TurnEnd, end.Activity)
	}
	late := feed(t, n, `{"type":"system","subtype":"task_notification","task_id":"task-1","tool_use_id":"t1","status":"completed","summary":"all done","usage":{"tool_uses":3,"duration_ms":90000}}`)
	done := oneUpdate(t, &late)
	if done.TurnID != call.TurnID || n.currentTurnID() != "" {
		t.Fatalf("late update turn = %q (current %q), want the call's turn %q and no open turn", done.TurnID, n.currentTurnID(), call.TurnID)
	}
	if meta := subagentMeta(t, &done); meta.Status != toolSucceeded || meta.Steps != 3 || meta.Duration.Seconds() != 90 {
		t.Fatalf("late metadata = %+v", meta)
	}
	if late.Activity == nil || late.Activity.BackgroundAgents != 0 {
		t.Fatalf("late activity = %+v, want the count to drop", late.Activity)
	}
}

// A background subagent still running when the stream ends died with the
// process: its end is unknown, and the live count clears.
func TestFinishSettlesRunningBackgroundSubagents(t *testing.T) {
	t.Parallel()
	n, _ := replaySubagents(t, "claude-2.1.339-subagent-stop.jsonl")
	feedLine(t, n, toolUseLine("t9", "Agent", `{"description":"d","run_in_background":true}`))
	feedLine(t, n, `{"type":"system","subtype":"task_started","task_id":"task-9","tool_use_id":"t9","is_backgrounded":true}`)
	obs := n.Finish()
	if len(obs.Updates) != 1 {
		t.Fatalf("updates = %d, want one for the running subagent", len(obs.Updates))
	}
	if meta := subagentMeta(t, &obs.Updates[0].After); meta.Status != subagentUnknown {
		t.Fatalf("status = %s, want unknown", meta.Status)
	}
	if obs.Activity == nil || obs.Activity.BackgroundAgents != 0 {
		t.Fatalf("activity = %+v, want cleared", obs.Activity)
	}
}

func TestTaskFrameForAnUnknownCallChangesNothing(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"system","subtype":"task_started","task_id":"task-1","tool_use_id":"nope"}`)
	if len(obs.Updates) != 0 || len(obs.Records) != 0 {
		t.Fatalf("an unknown task changed the transcript: %+v", obs)
	}
}

func TestSubagentFixturesCarryNoLocalPaths(t *testing.T) {
	t.Parallel()
	for _, name := range []string{"claude-2.1.339-subagents.jsonl", "claude-2.1.339-subagent-stop.jsonl"} {
		raw := readFile(t, filepath.Join("testdata", "fixtures", name))
		if strings.Contains(string(raw), "/tmp/") || strings.Contains(string(raw), "/home/") {
			t.Fatalf("%s carries a local path", name)
		}
	}
}

func TestErrorToolResultClearsBackgroundAgentsCount(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Agent", `{"description":"d","run_in_background":true}`))
	started := feed(t, n, `{"type":"system","subtype":"task_started","task_id":"task-1","tool_use_id":"t1","is_backgrounded":true}`)
	if started.Activity == nil || started.Activity.BackgroundAgents != 1 {
		t.Fatalf("started activity = %+v, want BackgroundAgents=1", started.Activity)
	}
	errObs := feed(t, n, `{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"boom"}]}}`)
	done := oneUpdate(t, &errObs)
	if meta := subagentMeta(t, &done); meta.Status != toolFailed {
		t.Fatalf("status = %s, want failed", meta.Status)
	}
	if errObs.Activity == nil || errObs.Activity.BackgroundAgents != 0 {
		t.Fatalf("error activity = %+v, want BackgroundAgents=0", errObs.Activity)
	}
}

func TestProgressRevisionsUpdateElapsedDurationWhenStepsAndToolUnchanged(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t2", "Agent", `{"description":"d","run_in_background":true}`))
	feedLine(t, n, `{"type":"system","subtype":"task_started","task_id":"task-1","tool_use_id":"t2","is_backgrounded":true}`)
	first := feed(t, n, progressLine("t2", 2, 1000))
	if len(first.Updates) != 1 {
		t.Fatalf("first updates = %d, want 1", len(first.Updates))
	}
	same := feed(t, n, progressLine("t2", 2, 1000))
	if len(same.Updates) != 0 {
		t.Fatalf("identical progress updates = %d, want 0", len(same.Updates))
	}
	later := feed(t, n, progressLine("t2", 2, 11000))
	upd := oneUpdate(t, &later)
	if meta := subagentMeta(t, &upd); meta.Duration.Seconds() != 11 {
		t.Fatalf("duration = %v, want 11s", meta.Duration)
	}
}

func TestFlushOnExitForwardsUpdateOnlyObservation(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Agent", `{"description":"d","run_in_background":true}`))
	s := &Session{
		normalizer:  n,
		obsCh:       make(chan Observation, 1),
		closeNotify: make(chan struct{}),
	}
	s.flushOnExit()
	select {
	case obs := <-s.obsCh:
		upd := oneUpdate(t, &obs)
		if meta := subagentMeta(t, &upd); meta.Status != subagentUnknown {
			t.Fatalf("status = %s, want unknown", meta.Status)
		}
	default:
		t.Fatal("flushOnExit dropped update-only observation")
	}
}
