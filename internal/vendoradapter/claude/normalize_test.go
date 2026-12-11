package claude

// Unit coverage of the §4 mapping rows the recorded fixture cannot reach
// (Edit/Write/MultiEdit file changes, TodoWrite plans, Task subagents), the
// VR-E08 rules (unknown events, nested streams) and the partial-delta data.

import (
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"strconv"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
)

// feed drives one JSON line through the normalizer and fails on error.
func feed(t *testing.T, n *Normalizer, line string) Observation {
	t.Helper()
	obs, err := n.Normalize([]byte(line))
	if err != nil {
		t.Fatalf("normalize %s: %v", line, err)
	}
	return obs
}

// metaOf returns the typed metadata, failing the test on a mismatch.
func metaOf[T transcript.Metadata](t *testing.T, m transcript.Metadata) T {
	t.Helper()
	v, ok := m.(T)
	if !ok {
		t.Fatalf("metadata has type %T, want %T", m, v)
	}
	return v
}

// contentOf returns the typed content, failing the test on a mismatch.
func contentOf[T transcript.Content](t *testing.T, c transcript.Content) T {
	t.Helper()
	v, ok := c.(T)
	if !ok {
		t.Fatalf("content has type %T, want %T", c, v)
	}
	return v
}

// feedRef feeds one line and returns the observation by pointer.
func feedRef(t *testing.T, n *Normalizer, line string) *Observation {
	t.Helper()
	obs := feed(t, n, line)
	return &obs
}

// feedLine drives one line whose observation the test does not inspect.
func feedLine(t *testing.T, n *Normalizer, line string) {
	t.Helper()
	if _, err := n.Normalize([]byte(line)); err != nil {
		t.Fatalf("normalize %s: %v", line, err)
	}
}

func oneRecord(t *testing.T, obs *Observation) transcript.Item {
	t.Helper()
	if len(obs.Records) != 1 || len(obs.Updates) != 0 {
		t.Fatalf("want exactly one record, got %d records and %d updates", len(obs.Records), len(obs.Updates))
	}
	return obs.Records[0]
}

func assistantLine(blocks string) string {
	return `{"type":"assistant","uuid":"u-a","session_id":"s","message":{"id":"m-1","model":"claude-sonnet-5-5","content":[` + blocks + `]}}`
}

func toolUseLine(id, name, input string) string {
	return assistantLine(`{"type":"tool_use","id":"` + id + `","name":"` + name + `","input":` + input + `}`)
}

func toolResultLine(id, content string, isError bool) string {
	errFlag := "false"
	if isError {
		errFlag = "true"
	}
	return `{"type":"user","uuid":"u-r","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"` + id + `","content":` + content + `,"is_error":` + errFlag + `}]}}`
}

func TestUnknownEventsBecomeUnsupportedNoticesWithRawRef(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	for _, line := range []string{
		`{"type":"system","subtype":"future_unknown_subtype","uuid":"u1","session_id":"s"}`,
		`{"type":"totally_new_thing","uuid":"u2","session_id":"s"}`,
	} {
		item := oneRecord(t, feedRef(t, n, line))
		if item.Kind != transcript.Notice {
			t.Fatalf("kind = %s, want notice", item.Kind)
		}
		meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
		if meta.Code != noticeCodeUnsupported || meta.Level != noticeLevelInfo {
			t.Fatalf("notice metadata = %+v", meta)
		}
		if item.RawRef == "" {
			t.Fatal("the notice lost the raw event reference (TR-06)")
		}
	}
}

func TestControlResponseBecomesRoutingData(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	obs := feed(t, n, `{"type":"control_response","response":{"subtype":"success","request_id":"req-1","response":{"commands":["clear"],"models":[]}}}`)
	if obs.ControlResponse == nil {
		t.Fatal("the control_response was not exposed as data")
	}
	if diff := cmp.Diff(&ControlResponse{RequestID: "req-1", Subtype: controlResponseSuccess}, obs.ControlResponse); diff != "" {
		t.Errorf("control_response mismatch (-want +got):\n%s", diff)
	}
	if len(obs.Records) != 0 {
		t.Fatalf("a routed control_response must not become a record, got %d", len(obs.Records))
	}

	errObs := feed(t, n, `{"type":"control_response","response":{"subtype":"error","request_id":"req-2","error":"refused"}}`)
	if errObs.ControlResponse == nil || errObs.ControlResponse.Subtype != "error" || errObs.ControlResponse.Error != "refused" {
		t.Fatalf("error answer = %+v, want the error routing data", errObs.ControlResponse)
	}
}

func TestControlResponseWithoutRequestIDStaysANotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, `{"type":"control_response","response":{"subtype":"success"}}`))
	if item.Kind != transcript.Notice {
		t.Fatalf("kind = %s, want a notice for an unroutable answer", item.Kind)
	}
	meta := metaOf[transcript.NoticeMetadata](t, item.Metadata)
	if meta.Code != noticeCodeUnsupported {
		t.Fatalf("notice code = %q, want unsupported_event", meta.Code)
	}
}

func TestWrongShapedKnownEventsBecomeNoticesNotErrors(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	for _, line := range []string{
		`{"type":"assistant","uuid":"u1","message":{"content":"a string where blocks belong"}}`,
		`{"type":"user","uuid":"u2","message":{"content":42}}`,
		`{"type":"result","uuid":"u3","usage":"not-an-object"}`,
		`{"type":"rate_limit_event","uuid":"u4","rate_limit_info":[]}`,
		`{"type":"stream_event","uuid":"u5","event":"no"}`,
	} {
		item := oneRecord(t, feedRef(t, n, line))
		if item.Kind != transcript.Notice {
			t.Fatalf("%s: want a notice for a wrong-shaped event, got %s", line, item.Kind)
		}
	}
}

func TestNonJSONLineFailsTyped(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	_, err := n.Normalize([]byte("this is not json"))
	if code := errcode.CodeOf(err); code != errcode.InvalidArgument {
		t.Fatalf("code = %s, want invalid_argument (%v)", code, err)
	}
}

func TestToolResultUpdatesToolCallStatusAndOutput(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	record := oneRecord(t, feedRef(t, n, toolUseLine("t1", "Read", `{"file_path":"notes.txt"}`)))
	if record.Kind != transcript.ToolCall {
		t.Fatalf("kind = %s, want tool_call", record.Kind)
	}
	obs := feed(t, n, toolResultLine("t1", `"the file says hi"`, false))
	if len(obs.Updates) != 1 {
		t.Fatalf("updates = %d, want 1", len(obs.Updates))
	}
	after := obs.Updates[0].After
	if meta := metaOf[transcript.ToolCallMetadata](t, after.Metadata); meta.Status != toolSucceeded {
		t.Fatalf("status = %s, want succeeded", meta.Status)
	}
	if content := contentOf[transcript.ToolCallContent](t, after.Content); content.Output != "the file says hi" {
		t.Fatalf("output = %q", content.Output)
	}
	if obs.Updates[0].Before.Revision != 0 || after.Revision != 1 {
		t.Fatalf("revision = %d -> %d, want 0 -> 1", obs.Updates[0].Before.Revision, after.Revision)
	}

	feedLine(t, n, toolUseLine("t2", "Bash", `{"command":"ls"}`))
	obs = feed(t, n, toolResultLine("t2", `"boom"`, true))
	if meta := metaOf[transcript.ToolCallMetadata](t, obs.Updates[0].After.Metadata); meta.Status != toolFailed {
		t.Fatalf("error result status = %s, want failed", meta.Status)
	}
}

func TestToolResultWithoutPendingItemBecomesNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, toolResultLine("ghost", `"late"`, false)))
	if item.Kind != transcript.Notice {
		t.Fatalf("kind = %s, want notice", item.Kind)
	}
}

func TestPermissionDeniedMarksToolCallDeniedAndKeepsIt(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Write", `{"file_path":"out.txt","content":"hi"}`))
	denied := feed(t, n, `{"type":"system","subtype":"permission_denied","tool_name":"Write","tool_use_id":"t1","message":"no","uuid":"u-d","session_id":"s"}`)
	if len(denied.Updates) != 1 {
		t.Fatalf("updates = %d, want 1", len(denied.Updates))
	}
	if meta := metaOf[transcript.ToolCallMetadata](t, denied.Updates[0].After.Metadata); meta.Status != toolDenied {
		t.Fatalf("status = %s, want denied", meta.Status)
	}
	// The error tool result that follows a denial reports it, it does not turn
	// the denial into a tool failure (VR-04).
	after := feed(t, n, toolResultLine("t1", `"you denied it"`, true)).Updates[0].After
	if meta := metaOf[transcript.ToolCallMetadata](t, after.Metadata); meta.Status != toolDenied {
		t.Fatalf("status after the error result = %s, want denied", meta.Status)
	}
	if after.Revision != 2 {
		t.Fatalf("revision = %d, want 2", after.Revision)
	}
	if contentOf[transcript.ToolCallContent](t, n.items["t1"].Content).Output == "" {
		t.Fatal("the denial message output was dropped")
	}
}

func TestFileToolsProduceFileChangeWithDiffFromInput(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name     string
		tool     string
		input    string
		change   string
		added    int
		removed  int
		wantDiff string
	}{
		{
			name: "write adds the whole content", tool: "Write",
			input:  `{"file_path":"new.txt","content":"hello\nworld\n"}`,
			change: "add", added: 2, removed: 0,
			wantDiff: "diff --git a/new.txt b/new.txt\n--- a/new.txt\n+++ b/new.txt\n+hello\n+world\n",
		},
		{
			name: "edit replaces one string", tool: "Edit",
			input:  `{"file_path":"app.go","old_string":"foo\nbar","new_string":"baz"}`,
			change: "modify", added: 1, removed: 2,
			wantDiff: "diff --git a/app.go b/app.go\n--- a/app.go\n+++ b/app.go\n-foo\n-bar\n+baz\n",
		},
		{
			name: "multiedit keeps every edit in order", tool: "MultiEdit",
			input:  `{"file_path":"app.go","edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":"d\ne"}]}`,
			change: "modify", added: 3, removed: 2,
			wantDiff: "diff --git a/app.go b/app.go\n--- a/app.go\n+++ b/app.go\n-a\n+b\n-c\n+d\n+e\n",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			feedLine(t, n, toolUseLine("t1", tc.tool, tc.input))
			obs := feed(t, n, toolResultLine("t1", `"ok"`, false))
			if len(obs.Records) != 1 {
				t.Fatalf("records = %d, want the file_change", len(obs.Records))
			}
			item := obs.Records[0]
			if item.Kind != transcript.FileChange {
				t.Fatalf("kind = %s, want file_change", item.Kind)
			}
			meta := metaOf[transcript.FileChangeMetadata](t, item.Metadata)
			if meta.Change != tc.change || meta.Added != tc.added || meta.Removed != tc.removed {
				t.Fatalf("metadata = %+v, want %s +%d -%d", meta, tc.change, tc.added, tc.removed)
			}
			content := contentOf[transcript.FileChangeContent](t, item.Content)
			if diff := cmp.Diff(tc.wantDiff, content.Diff); diff != "" {
				t.Errorf("diff mismatch (-want +got):\n%s", diff)
			}
		})
	}
}

func TestDeniedFileToolProducesNoFileChange(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Write", `{"file_path":"out.txt","content":"hi"}`))
	feedLine(t, n, `{"type":"system","subtype":"permission_denied","tool_name":"Write","tool_use_id":"t1","message":"no","uuid":"u-d","session_id":"s"}`)
	obs := feed(t, n, toolResultLine("t1", `"denied"`, true))
	if len(obs.Records) != 0 {
		t.Fatal("a denied write must not record a file_change")
	}
}

func TestTodoWriteBecomesPlan(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, toolUseLine("t1", "TodoWrite", `{"todos":[{"content":"boil","status":"in_progress"},{"content":"pour","status":"pending"}]}`))
	item := oneRecord(t, &obs)
	if item.Kind != transcript.Plan {
		t.Fatalf("kind = %s, want plan", item.Kind)
	}
	if meta := metaOf[transcript.PlanMetadata](t, item.Metadata); meta.Steps != 2 || meta.Current != 1 {
		t.Fatalf("metadata = %+v, want 2 steps at 1", meta)
	}
	// A second TodoWrite in the same turn updates the same plan item.
	obs = feed(t, n, toolUseLine("t2", "TodoWrite", `{"todos":[{"content":"boil","status":"completed"},{"content":"pour","status":"in_progress"}]}`))
	if len(obs.Updates) != 1 {
		t.Fatalf("updates = %d, want 1", len(obs.Updates))
	}
	if meta := metaOf[transcript.PlanMetadata](t, obs.Updates[0].After.Metadata); meta.Current != 2 {
		t.Fatalf("current = %d, want 2", meta.Current)
	}
	if obs.Updates[0].After.Revision != 1 {
		t.Fatalf("revision = %d, want 1", obs.Updates[0].After.Revision)
	}
}

func TestTaskToolUseBecomesSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, toolUseLine("t1", "Task", `{"subagent_type":"general-purpose","description":"check the build","prompt":"run go build"}`)))
	if item.Kind != transcript.Subagent {
		t.Fatalf("kind = %s, want subagent", item.Kind)
	}
	content := contentOf[transcript.SubagentContent](t, item.Content)
	if content.Name != "general-purpose" || content.Description != "check the build" {
		t.Fatalf("content = %+v", content)
	}
	obs := feed(t, n, toolResultLine("t1", `"build ok"`, false))
	after := obs.Updates[0].After
	if meta := metaOf[transcript.SubagentMetadata](t, after.Metadata); meta.Status != toolSucceeded {
		t.Fatalf("status = %s, want succeeded", meta.Status)
	}
	if content := contentOf[transcript.SubagentContent](t, after.Content); content.Result != "build ok" {
		t.Fatalf("result = %q", content.Result)
	}
}

func TestNestedEventsAreCountedAndItemizedForKnownSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, toolUseLine("t1", "Task", `{"subagent_type":"general-purpose","description":"d"}`))
	obs := feed(t, n, `{"type":"assistant","uuid":"u-n","parent_tool_use_id":"t1","session_id":"s","message":{"id":"m-2","content":[{"type":"text","text":"inner"}]}}`)
	if obs.Nested != 1 || len(obs.Records) != 1 {
		t.Fatalf("nested = %d, records = %d, want 1 and 1", obs.Nested, len(obs.Records))
	}
	if meta := metaOf[transcript.AssistantMessageMetadata](t, obs.Records[0].Metadata); meta.TaskID != "t1" {
		t.Fatalf("nested record task_id = %q, want t1", meta.TaskID)
	}
}

func TestSlashCommandListHidesTerminalCommandsInVendorOrder(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedLine(t, n, `{"type":"system","subtype":"init","claude_code_version":"2.1.319","session_id":"s","model":"m","permissionMode":"default","slash_commands":["model","example:plan","doctor","compact","color"],"terminal_slash_commands":["doctor","color"]}`)
	want := []string{"model", "example:plan", "compact"}
	if diff := cmp.Diff(want, n.SlashCommands()); diff != "" {
		t.Errorf("slash list mismatch (-want +got):\n%s", diff)
	}
}

func TestRateLimitEventBecomesQuotaItemsAndWindowData(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	line := `{"type":"rate_limit_event","uuid":"u-q","session_id":"s","rate_limit_info":{"status":"allowed","resetsAt":1794208200,"rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.17,"resetsAt":1794208200,"status":"allowed"},"seven_day":{"utilization":0.03,"resetsAt":1794744000,"status":"allowed"}}}}`
	obs := feed(t, n, line)
	if obs.Quota == nil || len(obs.Quota.Windows) != 2 {
		t.Fatalf("quota windows = %+v", obs.Quota)
	}
	if obs.Quota.Windows[0].Name != "five_hour" || obs.Quota.Windows[0].Utilization != 0.17 {
		t.Fatalf("five_hour window = %+v", obs.Quota.Windows[0])
	}
	if len(obs.Records) != 2 {
		t.Fatalf("records = %d, want one quota item per window", len(obs.Records))
	}
	meta := metaOf[transcript.QuotaMetadata](t, obs.Records[1].Metadata)
	if meta.Window != "seven_day" || meta.AccountID != "" {
		t.Fatalf("seven_day metadata = %+v, account stays empty until F9.10", meta)
	}
	if meta.ResetsAt.UTC().Unix() != 1794744000 {
		t.Fatalf("resets_at = %s", meta.ResetsAt)
	}
}

func TestRateLimitEventWithoutWindowsFallsBackToTopLevel(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"rate_limit_event","uuid":"u-q2","rate_limit_info":{"status":"blocked","resetsAt":1794208200,"rateLimitType":"seven_day"}}`)
	if obs.Quota == nil || len(obs.Quota.Windows) != 1 || obs.Quota.Windows[0].Name != "seven_day" {
		t.Fatalf("quota = %+v", obs.Quota)
	}
	if len(obs.Records) != 1 {
		t.Fatalf("records = %d, want 1", len(obs.Records))
	}
}

func streamLine(msg, event string) string {
	return `{"type":"stream_event","uuid":"u","api_message_id":"` + msg + `","event":` + event + `}`
}

func textDeltaEvent(index int, text string) string {
	return `{"type":"content_block_delta","index":` + strconv.Itoa(index) + `,"delta":{"type":"text_delta","text":"` + text + `"}}`
}

// The live partial carries the accumulated text under the id the recorded
// item gets, and tool-input deltas never stream.
func TestStreamPartialAccumulatesTextUnderTheRecordedItemID(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feed(t, n, streamLine("m-9", `{"type":"message_start","message":{"id":"m-9","content":[]}}`))
	if obs := feed(t, n, streamLine("m-9", `{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}`)); obs.Partial != nil {
		t.Fatal("block start must not expose a partial")
	}
	feed(t, n, streamLine("m-9", `{"type":"content_block_stop","index":0}`))
	feed(t, n, streamLine("m-9", `{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}`))
	first := feed(t, n, streamLine("m-9", textDeltaEvent(1, "hello ")))
	second := feed(t, n, streamLine("m-9", textDeltaEvent(1, "world")))
	if first.Partial == nil || second.Partial == nil {
		t.Fatal("text deltas must expose partials")
	}
	if first.Partial.Kind != transcript.AssistantMessage || second.Partial.Kind != transcript.AssistantMessage {
		t.Fatalf("text kind = %s, %s", first.Partial.Kind, second.Partial.Kind)
	}
	if first.Partial.Text != "hello " || second.Partial.Text != "hello world" {
		t.Fatalf("accumulated text = %q then %q", first.Partial.Text, second.Partial.Text)
	}
	feed(t, n, streamLine("m-9", `{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"tu-1","name":"Bash","input":{}}}`))
	if obs := feed(t, n, streamLine("m-9", `{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"a\":"}}`)); obs.Partial != nil {
		t.Fatalf("tool input must not stream, got %+v", obs.Partial)
	}
	feed(t, n, streamLine("m-9", `{"type":"content_block_stop","index":1}`))

	rec := oneRecord(t, feedRef(t, n, `{"type":"assistant","uuid":"u-a","session_id":"s","message":{"id":"m-9","model":"x","content":[{"type":"text","text":"hello world"}]}}`))
	if rec.ID != second.Partial.ItemID {
		t.Fatalf("recorded id %q != partial id %q", rec.ID, second.Partial.ItemID)
	}
}

func TestStreamPartialIDsFollowTheTextBlockOrdinal(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	ids := make([]string, 0, 2)
	for i, index := range []int{0, 2} {
		feed(t, n, streamLine("m-5", `{"type":"content_block_start","index":`+strconv.Itoa(index)+`,"content_block":{"type":"text","text":""}}`))
		obs := feed(t, n, streamLine("m-5", textDeltaEvent(index, "x")))
		ids = append(ids, obs.Partial.ItemID)
		feed(t, n, streamLine("m-5", `{"type":"content_block_stop","index":`+strconv.Itoa(index)+`}`))
		rec := oneRecord(t, feedRef(t, n, `{"type":"assistant","uuid":"u-`+strconv.Itoa(i)+`","session_id":"s","message":{"id":"m-5","model":"x","content":[{"type":"text","text":"x"}]}}`))
		if rec.ID != ids[i] {
			t.Fatalf("block %d: recorded id %q != partial id %q", i, rec.ID, ids[i])
		}
	}
	if ids[0] == ids[1] {
		t.Fatalf("two text blocks share the id %q", ids[0])
	}
}

func TestStreamStateIsClearedWhenTheMessageAndTurnEnd(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feed(t, n, streamLine("m-1", `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}`))
	feed(t, n, streamLine("m-1", textDeltaEvent(0, "a")))
	feed(t, n, streamLine("m-1", `{"type":"message_stop"}`))
	if len(n.streams) != 0 || len(n.streamOrdinals) != 0 {
		t.Fatalf("message_stop left state: %d blocks, %d ordinals", len(n.streams), len(n.streamOrdinals))
	}
	feed(t, n, streamLine("m-2", `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}`))
	feed(t, n, `{"type":"result","subtype":"success","uuid":"u-r","session_id":"s","result":"","usage":{}}`)
	if len(n.streams) != 0 || len(n.streamOrdinals) != 0 {
		t.Fatalf("turn end left state: %d blocks, %d ordinals", len(n.streams), len(n.streamOrdinals))
	}
}

func TestResultWithoutActiveTurnBecomesNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	item := oneRecord(t, feedRef(t, n, `{"type":"result","subtype":"success","uuid":"u-x","usage":{"input_tokens":1,"output_tokens":2}}`))
	if item.Kind != transcript.Notice {
		t.Fatalf("kind = %s, want notice", item.Kind)
	}
}

func TestFailedResultEndsTurnWithFailureCode(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t7")
	obs := feed(t, n, `{"type":"result","subtype":"error_max_turns","is_error":true,"uuid":"u-x","usage":{"input_tokens":1,"output_tokens":2},"total_cost_usd":0.5}`)
	if obs.TurnEnd == nil {
		t.Fatal("no turn end")
	}
	if obs.TurnEnd.Outcome != OutcomeFailed || obs.TurnEnd.FailureCode != "error_max_turns" {
		t.Fatalf("turn end = %+v", obs.TurnEnd)
	}
	if obs.TurnEnd.Usage.Cost != 0.5 || obs.TurnEnd.Usage.InputTokens != 1 {
		t.Fatalf("usage = %+v", obs.TurnEnd.Usage)
	}
	if len(obs.Records) != 1 || obs.Records[0].Kind != transcript.Usage {
		t.Fatalf("records = %+v, want the usage item", obs.Records)
	}
}

func TestNormalizeErrorsAreTypedNotPanics(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	var typed *errcode.Error
	_, err := n.Normalize([]byte("{"))
	if !errors.As(err, &typed) {
		t.Fatalf("error = %v, want a typed error", err)
	}
}

func TestToolUseWithoutIDBecomesNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, toolUseLine("", "Read", `{"file_path":"a"}`)))
	if item.Kind != transcript.Notice {
		t.Fatalf("kind = %s, want notice for a tool_use with no id", item.Kind)
	}
}

func TestPermissionDeniedForNonToolItemBecomesNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1-plan")
	// A plan item exists under the turn; a denial naming its id must not
	// rewrite the plan's metadata into a tool call.
	feedLine(t, n, toolUseLine("tu1", "TodoWrite", `{"todos":[{"content":"a","status":"pending"}]}`))
	item := oneRecord(t, feedRef(t, n, `{"type":"system","subtype":"permission_denied","tool_name":"X","tool_use_id":"t1-plan-plan","message":"no","uuid":"u-d2","session_id":"s"}`))
	if item.Kind != transcript.Notice {
		t.Fatalf("kind = %s, want notice", item.Kind)
	}
}

func normalizerMapCounts(n *Normalizer) (sendCount, steerCount, finishedCount int) {
	n.mu.Lock()
	defer n.mu.Unlock()
	return len(n.sendTurns), len(n.steerTurns), len(n.turnFinished)
}

func TestNormalizerMapsStayBoundedOverManyTurns(t *testing.T) {
	t.Parallel()

	n := NewNormalizer("session-test-bounded-maps")
	const turns = 1000

	for i := range turns {
		turnID := fmt.Sprintf("turn-%d", i)
		sendUUID := fmt.Sprintf("send-%d", i)
		steerUUID := fmt.Sprintf("steer-%d", i)

		n.BeginTurn(turnID)
		n.RegisterSend(turnID, sendUUID)
		n.RegisterSteer(turnID, steerUUID)

		feed(t, n, fmt.Sprintf(`{"type":"user","message":{"role":"user","content":[{"type":"text","text":"send"}]},"uuid":%q,"isReplay":true}`, sendUUID))
		feed(t, n, fmt.Sprintf(`{"type":"user","message":{"role":"user","content":[{"type":"text","text":"steer"}]},"uuid":%q,"isReplay":true}`, steerUUID))
		feed(t, n, fmt.Sprintf(`{"type":"result","subtype":"success","is_error":false,"result":"ok","uuid":"res-%d"}`, i))
	}

	sendCount, steerCount, finishedCount := normalizerMapCounts(n)
	if sendCount > 1 || steerCount > 1 || finishedCount > 1 {
		t.Fatalf("maps grew unbounded: sendTurns=%d, steerTurns=%d, turnFinished=%d",
			sendCount, steerCount, finishedCount)
	}
	if sendCount != 0 || steerCount != 0 || finishedCount != 0 {
		t.Fatalf("expected all maps to be 0 after completed turns, got sendTurns=%d, steerTurns=%d, turnFinished=%d",
			sendCount, steerCount, finishedCount)
	}
}

type logCapture struct {
	buf testutil.SyncBuffer
}

func newLogCapture() (*logCapture, *slog.Logger) {
	c := &logCapture{}
	logger := slog.New(slog.NewJSONHandler(&c.buf, &slog.HandlerOptions{Level: slog.LevelDebug}))
	return c, logger
}

func (c *logCapture) debugEntries(t *testing.T) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(c.buf.String()), "\n") {
		if line == "" {
			continue
		}
		var entry map[string]any
		if err := json.Unmarshal([]byte(line), &entry); err != nil {
			t.Fatalf("decode log line %q: %v", line, err)
		}
		if entry["level"] == "DEBUG" {
			out = append(out, entry)
		}
	}
	return out
}

func feedUnsupportedRepeat(t *testing.T, n *Normalizer, idx int, firstID string) string {
	t.Helper()
	line := fmt.Sprintf(`{"type":"system","subtype":"future_unknown","uuid":"u-%d","session_id":"s"}`, idx)
	obs := feed(t, n, line)
	if idx == 1 {
		item := oneRecord(t, &obs)
		if text := contentOf[transcript.NoticeContent](t, item.Content).Text; text != "system/future_unknown" {
			t.Fatalf("first notice text = %q, want system/future_unknown", text)
		}
		return item.ID
	}
	if len(obs.Records) != 0 || len(obs.Updates) != 1 {
		t.Fatalf("repeat %d: records=%d updates=%d, want 0 and 1", idx, len(obs.Records), len(obs.Updates))
	}
	upd := obs.Updates[0]
	if upd.After.ID != firstID || upd.After.RawRef != "u-1" {
		t.Fatalf("repeat %d: id=%q rawRef=%q, want %q and u-1", idx, upd.After.ID, upd.After.RawRef, firstID)
	}
	wantText := fmt.Sprintf("system/future_unknown ×%d", idx)
	if got := contentOf[transcript.NoticeContent](t, upd.After.Content).Text; got != wantText {
		t.Fatalf("repeat %d: text = %q, want %q", idx, got, wantText)
	}
	return firstID
}

func TestRepeatedUnsupportedEventUpdatesSingleNoticeWithCountAndLogsDebug(t *testing.T) {
	t.Parallel()
	cap1, logger1 := newLogCapture()
	n1 := NewNormalizerWithLogger("sess-1", logger1)
	n1.BeginTurn("turn-1")

	var firstID string
	for i := 1; i <= 5; i++ {
		firstID = feedUnsupportedRepeat(t, n1, i, firstID)
	}

	debugs := cap1.debugEntries(t)
	if len(debugs) != 5 {
		t.Fatalf("debug entries = %d, want 5", len(debugs))
	}
	for i, d := range debugs {
		wantRef := fmt.Sprintf("u-%d", i+1)
		if d["raw_ref"] != wantRef {
			t.Fatalf("debug[%d] raw_ref = %v, want %s", i, d["raw_ref"], wantRef)
		}
	}

	// A different unknown subtype produces a second distinct notice.
	other := oneRecord(t, feedRef(t, n1, `{"type":"system","subtype":"other_unknown","uuid":"u-other","session_id":"s"}`))
	if other.ID == firstID {
		t.Fatalf("different subtype reused notice id %q", firstID)
	}

	// A new session starts with a fresh counter.
	_, logger2 := newLogCapture()
	n2 := NewNormalizerWithLogger("sess-2", logger2)
	n2.BeginTurn("turn-1")
	fresh := oneRecord(t, feedRef(t, n2, `{"type":"system","subtype":"future_unknown","uuid":"u-fresh","session_id":"s"}`))
	if got := contentOf[transcript.NoticeContent](t, fresh.Content).Text; got != "system/future_unknown" {
		t.Fatalf("new session text = %q, want system/future_unknown", got)
	}
}

func thinkingDeltaEvent(index int, text string) string {
	return `{"type":"content_block_delta","index":` + strconv.Itoa(index) + `,"delta":{"type":"thinking_delta","thinking":"` + text + `"}}`
}

// Thinking streams accumulated under the id its reasoning item is recorded
// with, with the reasoning kind; the ordinal counts per block type, so a text
// block between two thinking blocks does not shift them.
func TestStreamPartialStreamsThinkingAsReasoningUnderTheRecordedItemID(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feed(t, n, streamLine("m-7", `{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}`))
	first := feed(t, n, streamLine("m-7", thinkingDeltaEvent(0, "hm ")))
	second := feed(t, n, streamLine("m-7", thinkingDeltaEvent(0, "ok")))
	if first.Partial == nil || second.Partial == nil {
		t.Fatal("thinking deltas must expose partials")
	}
	if second.Partial.Kind != transcript.Reasoning || first.Partial.Text != "hm " || second.Partial.Text != "hm ok" {
		t.Fatalf("partials = %+v, %+v", first.Partial, second.Partial)
	}
	rec := oneRecord(t, feedRef(t, n, `{"type":"assistant","uuid":"u-r","session_id":"s","message":{"id":"m-7","model":"x","content":[{"type":"thinking","thinking":"hm ok"}]}}`))
	if rec.Kind != transcript.Reasoning || rec.ID != second.Partial.ItemID {
		t.Fatalf("recorded %s %q != partial id %q", rec.Kind, rec.ID, second.Partial.ItemID)
	}
}

// The ordinal counts per block type, so a text block between two thinking
// blocks does not shift their ids, and each recorded id matches its partial.
func TestStreamPartialThinkingIDsIgnoreTextBlocksBetween(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	partials := make([]*Partial, 0, 3)
	for i, step := range []struct{ typ, text string }{{contentTypeThinking, "hm"}, {contentTypeText, "a"}, {contentTypeThinking, "again"}} {
		feed(t, n, streamLine("m-7", `{"type":"content_block_start","index":`+strconv.Itoa(i)+`,"content_block":{"type":"`+step.typ+`"}}`))
		delta := textDeltaEvent(i, step.text)
		if step.typ == contentTypeThinking {
			delta = thinkingDeltaEvent(i, step.text)
		}
		partials = append(partials, feed(t, n, streamLine("m-7", delta)).Partial)
		feed(t, n, streamLine("m-7", `{"type":"content_block_stop","index":`+strconv.Itoa(i)+`}`))
	}
	if partials[1].Kind != transcript.AssistantMessage || partials[0].ItemID == partials[2].ItemID {
		t.Fatalf("partials = %+v, %+v, %+v", partials[0], partials[1], partials[2])
	}
	for i, idx := range []int{0, 2} {
		rec := oneRecord(t, feedRef(t, n, `{"type":"assistant","uuid":"u-r`+strconv.Itoa(i)+`","session_id":"s","message":{"id":"m-7","model":"x","content":[{"type":"thinking","thinking":"x"}]}}`))
		if rec.Kind != transcript.Reasoning || rec.ID != partials[idx].ItemID {
			t.Fatalf("recorded %s %q != partial id %q", rec.Kind, rec.ID, partials[idx].ItemID)
		}
	}
}
