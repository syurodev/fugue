package claude

// FUG-333: a subagent resumed by SendMessage, replayed from the frame shapes
// claude 2.1.346 wrote (types and ids only): the resume names the subagent by
// a new tool_use id and its old task id, and its nested frames keep the
// original id and arrive after the lead's result.

import (
	"log/slog"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
)

const (
	resumeFixture = "claude-2.1.346-subagent-resume.jsonl"
	resumeAgent   = "toolu_fixture_resume_a"
	resumeSend    = "toolu_fixture_resume_s"
	resumeChild   = "toolu_fixture_resume_c"
	resumeTask    = "agentresume01"
	resumeTurn    = "turn-1"
	resumeName    = "general-purpose"
	resumeSession = "session-1"
)

// Line indexes of claude-2.1.346-subagent-resume.jsonl: the launch turn, then
// the turn in which the lead resumes the subagent.
const (
	resumeLineCall = iota
	resumeLineStarted
	resumeLineReceipt
	resumeLineNested
	resumeLineFailed
	resumeLineResult
	resumeLineSendCall
	resumeLineRestarted
	resumeLineSendResult
	resumeLineLeadResult
	resumeLineNestedText
	resumeLineNestedCall
	resumeLineNestedResult
	resumeLineUpdated
	resumeLineFinished
)

func feedRange(t *testing.T, n *Normalizer, lines [][]byte, from, to int) []Observation {
	t.Helper()
	out := make([]Observation, 0, to-from)
	for _, line := range lines[from:to] {
		out = append(out, feed(t, n, string(line)))
	}
	return out
}

// launched replays the launch turn: the subagent ends failed.
func launched(t *testing.T) (*Normalizer, [][]byte) {
	t.Helper()
	n := NewNormalizer(resumeSession)
	n.BeginTurn(resumeTurn)
	lines := readFixture(t, resumeFixture)
	feedRange(t, n, lines, resumeLineCall, resumeLineSendCall)
	return n, lines
}

// seededSubagent is the item a host stored for the failed subagent, with the model its frames named.
func seededSubagent(id, task string) transcript.Item {
	return transcript.Item{
		ID: id, SessionID: resumeSession, TurnID: resumeTurn, Kind: transcript.Subagent, Revision: 3,
		Metadata: transcript.SubagentMetadata{Status: toolFailed, TaskID: task, Steps: 2, Duration: 7 * time.Second, Background: true, ModelID: "claude-haiku-5-5"},
		Content:  transcript.SubagentContent{Name: resumeName, Description: "redacted"},
	}
}

func TestResumedSubagentReopensInTheSameProcess(t *testing.T) {
	t.Parallel()
	n, lines := launched(t)
	n.BeginTurn("turn-2")
	obs := feedRange(t, n, lines, resumeLineSendCall, len(lines))
	assertResumeLifecycle(t, obs[resumeLineRestarted-resumeLineSendCall:], 0)
	if len(n.subagentAlias) != 0 || len(n.subagentRuns) != 0 {
		t.Fatalf("after the final notification: aliases %v, runs %v, want none", n.subagentAlias, n.subagentRuns)
	}
}

func TestResumedSubagentReopensAfterARestart(t *testing.T) {
	t.Parallel()
	n := NewNormalizer(resumeSession)
	n.SeedSubagents([]transcript.Item{seededSubagent(resumeAgent, resumeTask)})
	n.BeginTurn("turn-3")
	lines := readFixture(t, resumeFixture)
	obs := feedRange(t, n, lines, resumeLineSendCall, len(lines))
	assertResumeLifecycle(t, obs[resumeLineRestarted-resumeLineSendCall:], 3)
}

// assertResumeLifecycle checks the frames from the resume's task_started on;
// revision is the revision of the item before the resume.
func assertResumeLifecycle(t *testing.T, obs []Observation, revision uint64) {
	t.Helper()
	assertReopened(t, &obs[0], revision)
	// After a restart the call was recorded too, so both lifecycles link it.
	assertResumeLinked(t, &obs[0])
	// The SendMessage row keeps showing as a plain tool call.
	for i := range obs[1].Updates {
		if kind := obs[1].Updates[i].After.Kind; kind != transcript.ToolCall {
			t.Fatalf("the SendMessage result changed a %s item", kind)
		}
	}
	assertNestedAfterResume(t, obs[3:7])
	assertFinished(t, &obs[7])
}

func assertReopened(t *testing.T, started *Observation, revision uint64) {
	t.Helper()
	if len(started.Updates) == 0 || started.Updates[0].Before.ID != resumeAgent {
		t.Fatalf("task_started changed %+v, want the original subagent", started.Updates)
	}
	before, after := started.Updates[0].Before, started.Updates[0].After
	if m := subagentMeta(t, &before); m.Status != toolFailed {
		t.Fatalf("before the resume = %+v, want failed", m)
	}
	m := subagentMeta(t, &after)
	if m.Status != subagentRunning || m.TaskID != resumeTask || m.Steps != 2 || m.Duration != 7*time.Second || !m.Background {
		t.Fatalf("after the resume = %+v, want running with the steps and duration kept", m)
	}
	assertReopenedBookkeeping(t, started, revision)
}

// assertResumeLinked checks that the SendMessage call records which run it
// brought back, by id only (FUG-592).
func assertResumeLinked(t *testing.T, started *Observation) {
	t.Helper()
	if len(started.Updates) != 2 {
		t.Fatalf("task_started updates = %d, want the subagent and the SendMessage call", len(started.Updates))
	}
	call := started.Updates[1].After
	if m := metaOf[transcript.ToolCallMetadata](t, call.Metadata); call.Kind != transcript.ToolCall || m.ToolName != "SendMessage" || m.Resumes != resumeAgent {
		t.Fatalf("SendMessage call = %s %+v, want it to name %s", call.Kind, m, resumeAgent)
	}
}

// reopenedUpdate is the subagent a resume's task_started reopened; the second
// update is the SendMessage call that now names it (FUG-592).
func reopenedUpdate(t *testing.T, obs *Observation) transcript.Item {
	t.Helper()
	if len(obs.Records) != 0 || len(obs.Updates) != 2 || obs.Updates[1].After.Kind != transcript.ToolCall {
		t.Fatalf("want the subagent and the call, got %d records and %d updates", len(obs.Records), len(obs.Updates))
	}
	return obs.Updates[0].After
}

func assertReopenedBookkeeping(t *testing.T, started *Observation, revision uint64) {
	t.Helper()
	before, after := started.Updates[0].Before, started.Updates[0].After
	if revision != 0 && (before.Revision != revision || after.Revision != revision+1) {
		t.Fatalf("revisions = %d -> %d, want %d -> %d", before.Revision, after.Revision, revision, revision+1)
	}
	if got := contentOf[transcript.SubagentContent](t, after.Content); got.Name != resumeName {
		t.Fatalf("content = %+v, want the original content kept", got)
	}
	if started.Activity == nil || started.Activity.BackgroundAgents != 1 {
		t.Fatalf("resume activity = %+v, want one background agent", started.Activity)
	}
}

func assertFinished(t *testing.T, done *Observation) {
	t.Helper()
	if len(done.Updates) != 1 {
		t.Fatalf("final notification updates = %d, want 1", len(done.Updates))
	}
	end := done.Updates[0].After
	if em := subagentMeta(t, &end); end.ID != resumeAgent || em.Status != toolSucceeded || em.Steps != 5 || em.Duration != 12*time.Second {
		t.Fatalf("final = %s %+v, want the original item succeeded with the new tally", end.ID, em)
	}
	if got := contentOf[transcript.SubagentContent](t, end.Content).Result; got != "redacted" {
		t.Fatalf("result = %q, want the final report", got)
	}
	if done.Activity == nil || done.Activity.BackgroundAgents != 0 {
		t.Fatalf("final activity = %+v, want no background agent", done.Activity)
	}
}

// assertNestedAfterResume checks the nested frames that follow the lead's
// result: text, a tool call, its result.
func assertNestedAfterResume(t *testing.T, nested []Observation) {
	t.Helper()
	text := oneRecord(t, &nested[0])
	if m := metaOf[transcript.AssistantMessageMetadata](t, text.Metadata); m.TaskID != resumeAgent || text.TurnID != resumeTurn {
		t.Fatalf("nested text = turn %s %+v, want the original subagent and its turn", text.TurnID, m)
	}
	if nested[0].Subagent == nil || nested[0].Subagent.ParentItemID != resumeAgent {
		t.Fatalf("nested text observation = %+v", nested[0].Subagent)
	}
	call := oneRecord(t, &nested[1])
	if m := metaOf[transcript.ToolCallMetadata](t, call.Metadata); call.ID != resumeChild || m.TaskID != resumeAgent {
		t.Fatalf("nested call = %s %+v", call.ID, m)
	}
	if got := oneUpdate(t, &nested[2]); got.ID != resumeChild {
		t.Fatalf("nested result updated %s, want the child call", got.ID)
	}
	if len(nested[3].Records)+len(nested[3].Updates) != 0 {
		t.Fatalf("task_updated changed the transcript: %+v", nested[3])
	}
}

func taskLine(subtype, toolUse, task, status string) string {
	return `{"type":"system","subtype":"` + subtype + `","task_id":"` + task + `","tool_use_id":"` + toolUse +
		`","status":"` + status + `","is_backgrounded":true,"usage":{"tool_uses":1,"duration_ms":1000}}`
}

func nestedTextLine(parent, msg string) string {
	return `{"type":"assistant","parent_tool_use_id":"` + parent + `","uuid":"u-` + msg + `","message":{"id":"` + msg +
		`","content":[{"type":"text","text":"redacted"}]}}`
}

// A second resume works like the first, and the tally keeps adding: the CLI
// reports usage per run, so every resumed run starts again from small numbers.
func TestSubagentCanBeResumedTwice(t *testing.T) {
	t.Parallel()
	n, lines := launched(t)
	n.BeginTurn("turn-2")
	feedRange(t, n, lines, resumeLineSendCall, len(lines))
	steps, total := 5, 12*time.Second // after the fixture's two runs
	for _, send := range []string{"toolu_fixture_resume_s2", "toolu_fixture_resume_s3"} {
		feedLine(t, n, toolUseLine(send, "SendMessage", `{}`))
		reopened := reopenedUpdate(t, feedRef(t, n, taskLine("task_started", send, resumeTask, "")))
		if m := subagentMeta(t, &reopened); reopened.ID != resumeAgent || m.Status != subagentRunning || m.Steps != steps || m.Duration != total {
			t.Fatalf("resume via %s = %s %+v, want the tally kept", send, reopened.ID, m)
		}
		if rec := oneRecord(t, feedRef(t, n, nestedTextLine(resumeAgent, "m-"+send))); rec.TurnID != resumeTurn {
			t.Fatalf("nested turn = %s", rec.TurnID)
		}
		steps, total = steps+1, total+time.Second
		ended := oneUpdate(t, feedRef(t, n, taskLine("task_notification", send, resumeTask, "failed")))
		if m := subagentMeta(t, &ended); m.Status != toolFailed || m.Steps != steps || m.Duration != total {
			t.Fatalf("after %s: %+v, want failed with %d steps in %s", send, m, steps, total)
		}
	}
}

// The progress of a resumed run adds to what the earlier runs counted.
func TestResumedRunProgressAddsToTheEarlierTally(t *testing.T) {
	t.Parallel()
	n, lines := launched(t)
	n.BeginTurn("turn-2")
	feedRange(t, n, lines, resumeLineSendCall, resumeLineRestarted+1)
	progress := `{"type":"system","subtype":"task_progress","task_id":"` + resumeTask + `","tool_use_id":"` + resumeSend +
		`","last_tool_name":"` + fixtureTool + `","usage":{"tool_uses":1,"duration_ms":746}}`
	got := oneUpdate(t, feedRef(t, n, progress))
	if m := subagentMeta(t, &got); m.Steps != 3 || m.Duration != 7746*time.Millisecond || m.ToolName != fixtureTool {
		t.Fatalf("progress = %+v, want 3 steps and 7.746 s in total", m)
	}
}

// A resumed run is detached from its tool call whatever the frame says: it
// survives the lead's result and its nested frames still attach.
func TestResumedRunOutlivesTheLeadResultWithoutIsBackgrounded(t *testing.T) {
	t.Parallel()
	for name, started := range map[string]string{
		"false":  `{"type":"system","subtype":"task_started","task_id":"` + resumeTask + `","tool_use_id":"` + resumeSend + `","is_backgrounded":false}`,
		"absent": `{"type":"system","subtype":"task_started","task_id":"` + resumeTask + `","tool_use_id":"` + resumeSend + `"}`,
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			n, _ := launched(t)
			n.BeginTurn("turn-2")
			feedLine(t, n, toolUseLine(resumeSend, "SendMessage", `{}`))
			reopened := reopenedUpdate(t, feedRef(t, n, started))
			if m := subagentMeta(t, &reopened); !m.Background {
				t.Fatalf("reopened = %+v, want background", m)
			}
			feedLine(t, n, resultLine)
			if rec := oneRecord(t, feedRef(t, n, nestedTextLine(resumeAgent, "m-late"))); rec.TurnID != resumeTurn {
				t.Fatalf("nested frame after the result = %+v", rec)
			}
		})
	}
}

// The resume memory is bounded: the oldest ended subagent is dropped, and a run
// that is live (taken out of the memory) is not affected by the eviction.
func TestResumeMemoryDropsTheOldestSubagent(t *testing.T) {
	t.Parallel()
	const extra = 2
	n := NewNormalizer(resumeSession)
	seed := make([]transcript.Item, 0, maxResumableSubagents+extra)
	for i := range maxResumableSubagents + extra {
		seed = append(seed, seededSubagent("toolu_old_"+strconv.Itoa(i), "task-"+strconv.Itoa(i)))
	}
	n.SeedSubagents(seed)
	n.BeginTurn("turn-3")
	resume := func(i int) Observation {
		send := "toolu_send_" + strconv.Itoa(i)
		feedLine(t, n, toolUseLine(send, "SendMessage", `{}`))
		return feed(t, n, taskLine("task_started", send, "task-"+strconv.Itoa(i), ""))
	}
	last := maxResumableSubagents + extra - 1
	if got := resume(last); len(got.Updates) != 2 {
		t.Fatalf("the newest subagent did not resume: %+v", got)
	}
	// Two more subagents end while it runs: the memory holds one entry over
	// its bound again and drops one more of the oldest.
	n.SeedSubagents([]transcript.Item{seededSubagent("toolu_more_1", "task-more-1"), seededSubagent("toolu_more_2", "task-more-2")})
	for i := range extra + 1 {
		if got := resume(i); len(got.Updates) != 0 {
			t.Fatalf("subagent %d was kept past the bound: %+v", i, got)
		}
	}
	if got := resume(extra + 1); len(got.Updates) != 2 {
		t.Fatalf("subagent %d, inside the bound, was dropped: %+v", extra+1, got)
	}
	if rec := oneRecord(t, feedRef(t, n, nestedTextLine("toolu_old_"+strconv.Itoa(last), "m-live"))); rec.ID == "" {
		t.Fatal("the live run lost its nested frames")
	}
	ended := oneUpdate(t, feedRef(t, n, taskLine("task_notification", "toolu_send_"+strconv.Itoa(last), "task-"+strconv.Itoa(last), "completed")))
	if m := subagentMeta(t, &ended); m.Status != toolSucceeded {
		t.Fatalf("live run ended %+v", m)
	}
}

// A task id no stored or live subagent owns changes nothing, with or without a
// seed that holds other subagents.
func TestFramesOfAnUnknownTaskChangeNothing(t *testing.T) {
	t.Parallel()
	for name, seed := range map[string][]transcript.Item{
		"no seed":          nil,
		"another subagent": {seededSubagent("toolu_other", "agentother01")},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer(resumeSession)
			n.SeedSubagents(seed)
			n.BeginTurn("turn-2")
			lines := readFixture(t, resumeFixture)
			obs := feedRange(t, n, lines, resumeLineSendCall, len(lines))
			for _, i := range []int{resumeLineRestarted, resumeLineNestedText, resumeLineNestedCall, resumeLineNestedResult, resumeLineFinished} {
				got := obs[i-resumeLineSendCall]
				if len(got.Updates)+len(got.Records) != 0 || got.Subagent != nil {
					t.Fatalf("line %d changed the transcript: %+v", i, got)
				}
			}
		})
	}
}

// A seeded subagent stays as stored until a task_started resumes it.
func TestSeededSubagentStaysFinishedUntilResumed(t *testing.T) {
	t.Parallel()
	n := NewNormalizer(resumeSession)
	n.SeedSubagents([]transcript.Item{seededSubagent(resumeAgent, resumeTask)})
	n.BeginTurn("turn-3")
	for _, line := range []string{
		taskLine("task_progress", resumeAgent, resumeTask, ""),
		taskLine("task_notification", resumeSend, resumeTask, "completed"),
		nestedTextLine(resumeAgent, "m-early"),
	} {
		if got := feed(t, n, line); len(got.Updates)+len(got.Records) != 0 {
			t.Fatalf("%s changed the transcript: %+v", line, got)
		}
	}
}

func TestParallelResumesDoNotCross(t *testing.T) {
	t.Parallel()
	n := NewNormalizer(resumeSession)
	n.BeginTurn(resumeTurn)
	for _, id := range []string{"1", "2"} {
		feedLine(t, n, toolUseLine("toolu_a"+id, "Agent", `{"run_in_background":true}`))
		feedLine(t, n, taskLine("task_started", "toolu_a"+id, "task"+id, ""))
		feedLine(t, n, taskLine("task_notification", "toolu_a"+id, "task"+id, "failed"))
	}
	feedLine(t, n, resultLine)
	n.BeginTurn("turn-2")
	for _, id := range []string{"1", "2"} {
		feedLine(t, n, toolUseLine("toolu_s"+id, "SendMessage", `{}`))
		if got := reopenedUpdate(t, feedRef(t, n, taskLine("task_started", "toolu_s"+id, "task"+id, ""))); got.ID != "toolu_a"+id {
			t.Fatalf("resume %s reopened %s", id, got.ID)
		}
	}
	for _, id := range []string{"2", "1"} {
		rec := oneRecord(t, feedRef(t, n, nestedTextLine("toolu_a"+id, "m-"+id)))
		if m := metaOf[transcript.AssistantMessageMetadata](t, rec.Metadata); m.TaskID != "toolu_a"+id {
			t.Fatalf("nested frame of %s attached to %s", id, m.TaskID)
		}
	}
	two := oneUpdate(t, feedRef(t, n, taskLine("task_notification", "toolu_s2", "task2", "completed")))
	if m := subagentMeta(t, &two); two.ID != "toolu_a2" || m.Status != toolSucceeded {
		t.Fatalf("second resume ended %s %+v", two.ID, m)
	}
	// The first resume is still running and still takes its own frames.
	if rec := oneRecord(t, feedRef(t, n, nestedTextLine("toolu_a1", "m-1b"))); rec.ID == "" {
		t.Fatal("the first resume lost its nested frames")
	}
	one := oneUpdate(t, feedRef(t, n, taskLine("task_notification", "toolu_s1", "task1", "failed")))
	if m := subagentMeta(t, &one); one.ID != "toolu_a1" || m.Status != toolFailed {
		t.Fatalf("first resume ended %s %+v", one.ID, m)
	}
}

func TestBackgroundShellIsNotMistakenForASubagent(t *testing.T) {
	t.Parallel()
	n, lines := launched(t)
	n.BeginTurn("turn-2")
	feedLine(t, n, toolUseLine("toolu_shell", fixtureTool, `{"run_in_background":true}`))
	for _, line := range []string{
		taskLine("task_started", "toolu_shell", "bashtask01", ""),
		taskLine("task_progress", "toolu_shell", "bashtask01", ""),
		taskLine("task_notification", "toolu_shell", "bashtask01", "completed"),
	} {
		if got := feed(t, n, line); len(got.Updates)+len(got.Records) != 0 {
			t.Fatalf("a shell task frame changed the transcript: %+v", got)
		}
	}
	// The failed subagent was not reopened by any of it.
	if got := feed(t, n, string(lines[resumeLineNestedText])); got.Subagent != nil || len(got.Records) != 0 {
		t.Fatalf("a nested frame found a subagent: %+v", got)
	}
}

// The ignored frame leaves a content-free debug line to diagnose it with.
func TestIgnoredTaskFrameIsLoggedWithoutContent(t *testing.T) {
	t.Parallel()
	var buf testutil.SyncBuffer
	n := NewNormalizerWithLogger(resumeSession, slog.New(slog.NewTextHandler(&buf, &slog.HandlerOptions{Level: slog.LevelDebug})))
	n.BeginTurn(resumeTurn)
	feedLine(t, n, `{"type":"system","subtype":"task_notification","task_id":"agentunknown","tool_use_id":"toolu_unknown","summary":"SECRET-SUMMARY"}`)
	feedLine(t, n, `{"type":"assistant","parent_tool_use_id":"toolu_unknown","uuid":"u-1","message":{"id":"m-9","model":"m","content":[{"type":"text","text":"SECRET-TEXT"}]}}`)
	logs := buf.String()
	for _, want := range []string{
		"event_type=system", "event_subtype=task_notification", "has_task_id=true", "has_tool_use_id=true",
		"event_type=assistant", "has_parent_tool_use_id=true",
	} {
		if !strings.Contains(logs, want) {
			t.Errorf("log lacks %q:\n%s", want, logs)
		}
	}
	if strings.Contains(logs, "SECRET") {
		t.Fatalf("the log carries frame content:\n%s", logs)
	}
}

// A frame that names any other tool call reopens the subagent but leaves that
// call alone: its row keeps showing what it ran.
func TestAResumeFrameNamingAnotherToolLinksNothing(t *testing.T) {
	t.Parallel()
	n, _ := launched(t)
	n.BeginTurn("turn-2")
	feedLine(t, n, toolUseLine(resumeSend, "Bash", `{"command":"make build"}`))
	reopened := oneUpdate(t, feedRef(t, n, taskLine("task_started", resumeSend, resumeTask, "")))
	if reopened.ID != resumeAgent {
		t.Fatalf("reopened = %s, want %s", reopened.ID, resumeAgent)
	}
}
