package claude

import (
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	hookItemID      = "hook-h1"
	hookStartedLine = `{"type":"system","subtype":"hook_started","hook_id":"h1","hook_name":"SessionStart:startup","hook_event":"SessionStart","uuid":"u-hs","session_id":"s"}`
	hookDoneLine    = `{"type":"system","subtype":"hook_response","hook_id":"h1","hook_name":"SessionStart:startup","hook_event":"SessionStart","output":"{}\n","exit_code":0,"outcome":"success","uuid":"u-hr","session_id":"s"}`
	resultLine      = `{"type":"result","subtype":"success","is_error":false,"uuid":"u-res","session_id":"s","usage":{}}`
)

func hookOf(t *testing.T, item *transcript.Item) (transcript.NoticeMetadata, transcript.NoticeContent) {
	t.Helper()
	if item.Kind != transcript.Notice {
		t.Fatalf("item kind = %s, want notice", item.Kind)
	}
	return metaOf[transcript.NoticeMetadata](t, item.Metadata), contentOf[transcript.NoticeContent](t, item.Content)
}

func TestHookStartedAndResponseBecomeOneNoticeWithTheOutput(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	if obs := feed(t, n, hookStartedLine); len(obs.Records) != 0 {
		t.Fatalf("hook_started alone produced %d records, want 0", len(obs.Records))
	}
	item := oneRecord(t, feedRef(t, n, hookDoneLine))
	meta, content := hookOf(t, &item)
	if meta.Code != transcript.NoticeHook || meta.Level != noticeLevelInfo || item.TurnID != "t1" || item.ID != hookItemID {
		t.Fatalf("hook item = %+v meta %+v", item, meta)
	}
	zero := 0
	want := transcript.NoticeContent{Text: "{}\n", Hook: "SessionStart:startup", Event: "SessionStart", Outcome: "success", ExitCode: &zero}
	if diff := cmp.Diff(want, content); diff != "" {
		t.Fatalf("hook content (-want +got):\n%s", diff)
	}
	if err := item.Validate(); err != nil {
		t.Fatalf("hook item invalid: %v", err)
	}
}

func TestHookLevelIsErrorForNonZeroExitOrFailedOutcome(t *testing.T) {
	t.Parallel()
	cases := map[string]struct {
		fields string
		want   string
	}{
		"exit 2":         {`"exit_code":2,"outcome":"success"`, levelError},
		"outcome error":  {`"exit_code":0,"outcome":"error"`, levelError},
		"outcome cancel": {`"exit_code":0,"outcome":"cancelled"`, noticeLevelInfo},
		"success":        {`"exit_code":0,"outcome":"success"`, noticeLevelInfo},
		"no exit code":   {`"outcome":"success"`, noticeLevelInfo},
	}
	for name, tc := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			n := NewNormalizer("s")
			n.BeginTurn("t1")
			line := `{"type":"system","subtype":"hook_response","hook_id":"h","hook_name":"n","hook_event":"e","stderr":"boom",` + tc.fields + `,"uuid":"u","session_id":"s"}`
			item := oneRecord(t, feedRef(t, n, line))
			meta, content := hookOf(t, &item)
			if meta.Level != tc.want {
				t.Fatalf("level = %q, want %q", meta.Level, tc.want)
			}
			if content.Text != "boom" {
				t.Fatalf("output = %q, want the stderr when no combined output is given", content.Text)
			}
		})
	}
}

func TestStartupHooksAttachToTheFirstTurn(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	feedLine(t, n, hookStartedLine)
	if obs := feed(t, n, hookDoneLine); len(obs.Records) != 0 {
		t.Fatalf("a hook before any turn must wait, got %d records", len(obs.Records))
	}
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"command_lifecycle","state":"queued","uuid":"u-q","session_id":"s"}`)
	item := oneRecord(t, &obs)
	if item.TurnID != "t1" || item.ID != hookItemID {
		t.Fatalf("held hook = %+v, want it on t1", item)
	}
}

func TestHookWithoutResponseBecomesUnknownWhenTheTurnEnds(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, hookStartedLine)
	obs := feed(t, n, resultLine)
	if len(obs.Records) != 2 {
		t.Fatalf("records = %d, want the unknown hook then usage", len(obs.Records))
	}
	meta, content := hookOf(t, &obs.Records[0])
	if content.Outcome != transcript.HookOutcomeUnknown || content.ExitCode != nil || meta.Level != noticeLevelInfo || obs.Records[0].TurnID != "t1" {
		t.Fatalf("unfinished hook = %+v %+v", meta, content)
	}
	if obs.Records[1].Kind != transcript.Usage {
		t.Fatalf("second record = %s, want usage", obs.Records[1].Kind)
	}
	if again := feed(t, n, resultLine); len(again.Records) > 1 {
		t.Fatal("the unfinished hook must be emitted once")
	}
}

func TestFinishFlushesUnfinishedHooksAndClearsActivity(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, hookStartedLine)
	feedLine(t, n, `{"type":"command_lifecycle","state":"queued","uuid":"u-q","session_id":"s"}`)
	obs := n.Finish()
	if len(obs.Records) != 1 || obs.Records[0].ID != hookItemID {
		t.Fatalf("Finish records = %+v", obs.Records)
	}
	if obs.Activity == nil || *obs.Activity != (vendor.Activity{}) {
		t.Fatalf("Finish activity = %+v, want cleared", obs.Activity)
	}
	if again := n.Finish(); len(again.Records) != 0 || again.Activity != nil {
		t.Fatal("a second Finish must report nothing")
	}
}

func TestHookOutputNeverReachesTheDebugLog(t *testing.T) {
	t.Parallel()
	capture, logger := newLogCapture()
	n := NewNormalizerWithLogger("s", logger)
	n.BeginTurn("t1")
	feedLine(t, n, hookStartedLine)
	feedLine(t, n, strings.Replace(hookDoneLine, `"output":"{}\n"`, `"output":"sk-super-secret-token"`, 1))
	feedLine(t, n, `{"type":"system","subtype":"thinking_tokens","estimated_tokens":10,"estimated_tokens_delta":10,"uuid":"u","session_id":"s"}`)
	for _, entry := range capture.debugEntries(t) {
		for _, v := range entry {
			if s, ok := v.(string); ok && strings.Contains(s, "super-secret") {
				t.Fatalf("a DEBUG log carries hook output: %v", entry)
			}
		}
	}
	if raw := capture.buf.String(); strings.Contains(raw, "super-secret") {
		t.Fatalf("the log carries hook output: %s", raw)
	}
}

func TestStatusNoticeAndActivityTransitions(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	step := func(line string, want *vendor.Activity, records int) {
		t.Helper()
		obs := feed(t, n, line)
		if len(obs.Records) != records {
			t.Fatalf("%s: records = %d, want %d", line, len(obs.Records), records)
		}
		if diff := cmp.Diff(want, obs.Activity); diff != "" {
			t.Fatalf("%s: activity (-want +got):\n%s", line, diff)
		}
	}
	act := func(name string, tokens int64) *vendor.Activity {
		return &vendor.Activity{Name: name, ThinkingTokens: tokens}
	}
	step(`{"type":"command_lifecycle","state":"queued","uuid":"a","session_id":"s"}`, act("queued", 0), 0)
	step(`{"type":"command_lifecycle","state":"queued","uuid":"a2","session_id":"s"}`, nil, 0)
	step(`{"type":"command_lifecycle","state":"started","uuid":"b","session_id":"s"}`, act("", 0), 0)
	step(`{"type":"system","subtype":"status","status":"requesting","uuid":"c","session_id":"s"}`, act("requesting", 0), 0)
	step(`{"type":"system","subtype":"thinking_tokens","estimated_tokens":50,"estimated_tokens_delta":50,"uuid":"d","session_id":"s"}`, act("requesting", 50), 0)
	step(`{"type":"system","subtype":"thinking_tokens","estimated_tokens":256,"estimated_tokens_delta":206,"uuid":"e","session_id":"s"}`, act("requesting", 256), 0)
	step(assistantLine(`{"type":"text","text":"hi"}`), act("", 256), 1)
	// A real status is a notice and the activity while it lasts; a blank one is "requesting".
	step(`{"type":"system","subtype":"status","status":"compacting","uuid":"f","session_id":"s"}`, act("compacting", 256), 1)
	step(`{"type":"system","subtype":"status","status":null,"uuid":"g","session_id":"s"}`, act("requesting", 256), 0)
	step(resultLine, act("", 0), 1)
	step(`{"type":"command_lifecycle","state":"completed","uuid":"h","session_id":"s"}`, nil, 0)
}

func TestCompletedClearsEveryActivityOfTheTurn(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, `{"type":"system","subtype":"thinking_tokens","estimated_tokens":7,"estimated_tokens_delta":7,"uuid":"d","session_id":"s"}`)
	feedLine(t, n, `{"type":"system","subtype":"status","status":"requesting","uuid":"c","session_id":"s"}`)
	obs := feed(t, n, `{"type":"command_lifecycle","state":"completed","uuid":"h","session_id":"s"}`)
	if obs.Activity == nil || *obs.Activity != (vendor.Activity{}) {
		t.Fatalf("activity after completed = %+v, want cleared", obs.Activity)
	}
}

func TestUnknownLifecycleStateIsAnUnsupportedNotice(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	item := oneRecord(t, feedRef(t, n, `{"type":"command_lifecycle","state":"paused","uuid":"x","session_id":"s"}`))
	if got := contentOf[transcript.NoticeContent](t, item.Content).Text; got != "command_lifecycle/paused" {
		t.Fatalf("notice text = %q", got)
	}
}
