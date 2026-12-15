package claude

// FUG-187: the stream frames the Claude SDK parity work mapped stop emitting
// notice(unsupported_event). The tests pin what each frame does instead: a
// quiet notice, a live-activity change, a refreshed command list, or silence.

import (
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

// TestParityFramesNeverBecomeUnsupportedNotices feeds every frame the parity
// work mapped; none may surface as notice(unsupported_event).
func TestParityFramesNeverBecomeUnsupportedNotices(t *testing.T) {
	t.Parallel()
	lines := []string{
		`{"type":"tool_progress","tool_use_id":"toolu-1","elapsed_seconds":1.5}`,
		`{"type":"conversation_reset"}`,
		`{"type":"system","subtype":"api_retry","error":"server_error","error_status":500,"attempt":1,"max_retries":10}`,
		`{"type":"system","subtype":"hook_progress","hook_id":"h-1"}`,
		`{"type":"system","subtype":"task_updated","task_id":"t-1","status":"running"}`,
		`{"type":"system","subtype":"task_progress","task_id":"t-1","progress":0.5}`,
		`{"type":"system","subtype":"background_tasks_changed"}`,
		`{"type":"system","subtype":"commands_changed"}`,
		`{"type":"system","subtype":"commands_changed","slash_commands":["clear","review"],"terminal_slash_commands":["exit"]}`,
		`{"type":"system","subtype":"commands_changed","commands":[{"name":"clear","description":"d","builtin":true}]}`,
		`{"type":"system","subtype":"commands_changed","commands":["clear","review"]}`,
		`{"type":"system","subtype":"local_command_output","content":"done"}`,
		`{"type":"system","subtype":"files_persisted","files":["a.go"]}`,
		`{"type":"system","subtype":"memory_recall","query":"notes"}`,
	}
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	for _, line := range lines {
		obs := feed(t, n, line)
		if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); ok {
			t.Errorf("%s became notice(%s)", line, label)
		}
	}
}

// TestToolProgressKeepsTheLiveActivity pins the silence of a progress tick:
// no item, and the activity the turn already reports stays untouched.
func TestToolProgressKeepsTheLiveActivity(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, `{"type":"system","subtype":"status","status":"requesting"}`)
	obs := feed(t, n, `{"type":"tool_progress","tool_use_id":"toolu-1"}`)
	if len(obs.Records) != 0 || obs.Activity != nil {
		t.Fatalf("tool_progress produced %d records and activity %+v, want silence", len(obs.Records), obs.Activity)
	}
}

// The command names the refresh tests assert on; the vendor's own JSON spells
// them inside the frame literals.
const (
	commandClear   = "clear"
	commandCompact = "compact"
	commandReview  = "review"
	jsonNull       = "null"
)

func TestCommandsChangedRefreshesTheCommandList(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedLine(t, n, `{"type":"system","subtype":"init","session_id":"uuid-fake","claude_code_version":"2.1.331","model":"claude-sonnet-5-5","permissionMode":"default","slash_commands":["clear","compact"],"terminal_slash_commands":["exit"]}`)
	if diff := cmp.Diff(plainCommands(commandClear, commandCompact), n.SlashCommands()); diff != "" {
		t.Fatalf("init commands (-want +got):\n%s", diff)
	}
	feedLine(t, n, `{"type":"system","subtype":"commands_changed","slash_commands":["compact","clear","review","exit"],"terminal_slash_commands":["exit"]}`)
	if diff := cmp.Diff(plainCommands(commandCompact, commandClear, commandReview), n.SlashCommands()); diff != "" {
		t.Fatalf("commands_changed commands (-want +got):\n%s", diff)
	}
	feedLine(t, n, `{"type":"system","subtype":"commands_changed"}`)
	if diff := cmp.Diff(plainCommands(commandCompact, commandClear, commandReview), n.SlashCommands()); diff != "" {
		t.Fatalf("a frame without a list must not change the list (-want +got):\n%s", diff)
	}
}

func TestAPIRetrySetsActivityAndASafeNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"system","subtype":"api_retry","error":"secret-header-value","error_status":429,"attempt":2,"max_retries":10}`)
	if obs.Activity == nil || obs.Activity.Name != activityRetrying {
		t.Fatalf("activity = %+v, want %q", obs.Activity, activityRetrying)
	}
	rec := oneRecord(t, &obs)
	if rec.Kind != transcript.Notice {
		t.Fatalf("kind = %q, want notice", rec.Kind)
	}
	meta := metaOf[transcript.NoticeMetadata](t, rec.Metadata)
	if meta.Code != noticeCodeAPIRetry || meta.Level != noticeLevelWarn {
		t.Fatalf("notice metadata = %+v", meta)
	}
	content := contentOf[transcript.NoticeContent](t, rec.Content)
	if !strings.Contains(content.Text, "HTTP 429") || strings.Contains(content.Text, "secret-header-value") {
		t.Fatalf("notice text = %q, want the safe retry text with the status only", content.Text)
	}
	repeat := feed(t, n, `{"type":"system","subtype":"api_retry","attempt":3}`)
	if len(repeat.Updates) != 1 || len(repeat.Records) != 0 {
		t.Fatalf("second retry = %d updates and %d records, want one update", len(repeat.Updates), len(repeat.Records))
	}
	after := contentOf[transcript.NoticeContent](t, repeat.Updates[0].After.Content)
	if !strings.Contains(after.Text, "×2") || strings.Contains(after.Text, "HTTP") {
		t.Fatalf("second retry text = %q, want the counter without a stale status", after.Text)
	}
}

func TestAPIRetryWithAMalformedPayloadStaysUnsupported(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"system","subtype":"api_retry","error_status":"500"}`)
	if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); !ok || label != "system/api_retry" {
		t.Fatalf("label = (%q,%v), want system/api_retry", label, ok)
	}
}

func TestConversationResetEndsTheLiveActivityAndNotices(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, `{"type":"system","subtype":"status","status":"requesting"}`)
	obs := feed(t, n, `{"type":"conversation_reset","uuid":"evt-1"}`)
	rec := oneRecord(t, &obs)
	meta := metaOf[transcript.NoticeMetadata](t, rec.Metadata)
	if meta.Code != noticeCodeConversationReset || meta.Level != noticeLevelInfo {
		t.Fatalf("notice metadata = %+v", meta)
	}
	content := contentOf[transcript.NoticeContent](t, rec.Content)
	if content.Text != conversationResetText {
		t.Fatalf("notice text = %q", content.Text)
	}
	if obs.Activity == nil || *obs.Activity != (vendor.Activity{}) {
		t.Fatalf("activity = %+v, want the zero value", obs.Activity)
	}
	if rec.TurnID != "t1" || rec.RawRef != "evt-1" {
		t.Fatalf("item identity = turn %q raw %q, want t1/evt-1", rec.TurnID, rec.RawRef)
	}
}

// FUG-337: claude 2.1.346 sends the command objects in `commands`. The list
// refreshes with descriptions, the terminal-only command remembered from init
// stays hidden and nothing reaches the transcript.
func TestCommandsChangedReadsCommandObjects(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	for _, obs := range feedFixture(t, n, "commands-2.1.346-commands-changed.jsonl") {
		if len(obs.Records) != 0 {
			t.Fatalf("a commands_changed frame produced %d records, want silence", len(obs.Records))
		}
	}
	want := []vendor.SlashCommand{
		{Name: commandCompact, Description: "Summarize the conversation"},
		{Name: "example-plugin:review", Description: "Review a change, fake text"},
		{Name: "fresh-skill", Description: "A skill that landed mid-session with two lines"},
	}
	if diff := cmp.Diff(want, n.SlashCommands()); diff != "" {
		t.Fatalf("refreshed list (-want +got):\n%s", diff)
	}
}

type commandsShapeCase struct {
	name        string
	commands    string
	wantNames   []string
	unsupported bool
}

func TestCommandsChangedShapes(t *testing.T) {
	t.Parallel()
	hugeCount := `[` + strings.Repeat(`{"name":"c"},`, maxCommandEntries*3) + `{"name":"c"}]`
	tests := []commandsShapeCase{
		{name: "names", commands: `["a","b","exit"]`, wantNames: []string{"a", "b"}},
		{name: "objects", commands: `[{"name":"a"},{"name":"/b"},{"name":""},{"name":"exit"}]`, wantNames: []string{"a", "b"}},
		{name: jsonNull, commands: jsonNull, wantNames: []string{"keep"}},
		{name: "objects without names", commands: `[{}]`, unsupported: true},
		{name: "objects with unknown keys only", commands: `[{"foo":1}]`, unsupported: true},
		{name: "empty list", commands: `[]`, wantNames: []string{}},
		{name: "wrong entry types", commands: `[1,2]`, unsupported: true},
		{name: "mixed entries", commands: `["a",{"name":"b"}]`, unsupported: true},
		{name: "wrong name type", commands: `[{"name":5}]`, unsupported: true},
		{name: "not a list", commands: `{"a":"b"}`, unsupported: true},
		{name: "huge list", commands: hugeCount, wantNames: bounded("c", maxCommandEntries)},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			runCommandsShape(t, tc)
		})
	}
}

func bounded(name string, count int) []string {
	return slices.Repeat([]string{name}, count)
}

func runCommandsShape(t *testing.T, tc commandsShapeCase) {
	t.Helper()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, `{"type":"system","subtype":"init","session_id":"s","model":"m","permissionMode":"default","slash_commands":["keep","exit"],"terminal_slash_commands":["exit"]}`)
	obs := feed(t, n, `{"type":"system","subtype":"commands_changed","commands":`+tc.commands+`}`)
	label, isNotice := vendor.UnsupportedNoticeLabel(obs.Records)
	if isNotice != tc.unsupported || (isNotice && label != "system/commands_changed") {
		t.Fatalf("notice = (%q,%v), want unsupported=%v", label, isNotice, tc.unsupported)
	}
	want := tc.wantNames
	if tc.unsupported {
		want = []string{"keep"}
	}
	if diff := cmp.Diff(want, commandNames(n.SlashCommands())); diff != "" {
		t.Fatalf("list (-want +got):\n%s", diff)
	}
}

// A frame's own terminal list applies to that frame only; the list from
// system/init stays remembered for the frames that carry none.
func TestCommandsChangedTerminalListIsPerFrame(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedLine(t, n, `{"type":"system","subtype":"init","session_id":"s","model":"m","permissionMode":"default","slash_commands":["a"],"terminal_slash_commands":["exit"]}`)
	feedLine(t, n, `{"type":"system","subtype":"commands_changed","slash_commands":["a","q","exit"],"terminal_slash_commands":["q"]}`)
	if diff := cmp.Diff(plainCommands("a", "exit"), n.SlashCommands()); diff != "" {
		t.Fatalf("frame with its own list (-want +got):\n%s", diff)
	}
	feedLine(t, n, `{"type":"system","subtype":"commands_changed","slash_commands":["a","q","exit"]}`)
	if diff := cmp.Diff(plainCommands("a", "q"), n.SlashCommands()); diff != "" {
		t.Fatalf("later frame without a list (-want +got):\n%s", diff)
	}
}
