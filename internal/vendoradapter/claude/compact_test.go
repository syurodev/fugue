package claude

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	compactBoundaryLine = `{"type":"system","subtype":"compact_boundary","uuid":"u-cb","session_id":"s","compact_metadata":{"trigger":"manual","pre_tokens":27459}}`
	summaryLine         = `{"type":"user","message":{"role":"user","content":"Summary: example"},"uuid":"u-sum","session_id":"s","isSynthetic":true}`
)

func TestPermissionCheckSetsAndClearsTheActivity(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	obs := feed(t, n, `{"type":"system","subtype":"permission_check_status","tool_use_id":"tu","status":"checking","uuid":"u1"}`)
	if len(obs.Records) != 0 || obs.Activity == nil || obs.Activity.Name != "checking_permission" {
		t.Fatalf("checking observation = %+v activity %+v", obs, obs.Activity)
	}
	obs = feed(t, n, `{"type":"system","subtype":"permission_check_status","tool_use_id":"tu","status":"done","uuid":"u2"}`)
	if len(obs.Records) != 0 || obs.Activity == nil || obs.Activity.Name != "" {
		t.Fatalf("done observation = %+v activity %+v", obs, obs.Activity)
	}
	if obs := feed(t, n, `{"type":"system","subtype":"permission_check_status","status":"later","uuid":"u3"}`); len(obs.Records) != 1 {
		t.Fatalf("an unknown status must stay an unsupported notice, got %+v", obs)
	}
}

func TestLifecycleCancelledDiscardedRefused(t *testing.T) {
	t.Parallel()
	for _, state := range []string{"cancelled", "discarded"} {
		n := NewNormalizer("s")
		n.BeginTurn("t1")
		feedLine(t, n, `{"type":"command_lifecycle","state":"queued"}`)
		obs := feed(t, n, `{"type":"command_lifecycle","state":"`+state+`"}`)
		if len(obs.Records) != 0 || obs.Activity == nil || obs.Activity.Name != "" {
			t.Fatalf("%s: observation %+v activity %+v, want only a cleared activity", state, obs, obs.Activity)
		}
	}
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	feedLine(t, n, `{"type":"command_lifecycle","state":"queued"}`)
	obs := feed(t, n, `{"type":"command_lifecycle","state":"refused","uuid":"u-r","reason":"vendor words must not leak"}`)
	item := oneRecord(t, &obs)
	meta, content := hookOf(t, &item)
	if meta.Code != "status" || meta.Level != "warning" || content.Text != "Claude did not accept this message" || obs.Activity == nil || obs.Activity.Name != "" {
		t.Fatalf("refused = meta %+v content %+v activity %+v", meta, content, obs.Activity)
	}
}

func TestInterruptEchoIsMatchedByStructureOnly(t *testing.T) {
	t.Parallel()
	marker := `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"uuid":"u-i"}`
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	if obs := feed(t, n, marker); len(obs.Records) != 0 || len(obs.Updates) != 0 {
		t.Fatalf("the interrupt echo produced %+v, want nothing", obs)
	}
	// Anything that is not exactly that one text block is still reported.
	for name, line := range map[string]string{
		"other text":   `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user] and more"}]},"uuid":"a"}`,
		"two blocks":   `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"},{"type":"text","text":"x"}]},"uuid":"b"}`,
		"with result":  `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"},{"type":"tool_result","tool_use_id":"nope","content":"x"}]},"uuid":"c"}`,
		"bare string":  `{"type":"user","message":{"role":"user","content":"[Request interrupted by user]"},"uuid":"d"}`,
		"plain prompt": `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hello"}]},"uuid":"e"}`,
	} {
		obs := feed(t, normalizerInTurn(), line)
		if len(obs.Records) != 1 {
			t.Errorf("%s: want one unsupported notice, got %+v", name, obs)
		}
	}
}

// normalizerInTurn builds a normalizer with an active turn "t1".
func normalizerInTurn() *Normalizer {
	n := NewNormalizer("s")
	n.BeginTurn("t1")
	return n
}

func TestCompactBoundaryThenSummaryExtendsTheSameNotice(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	item := oneRecord(t, feedRef(t, n, compactBoundaryLine))
	meta, content := hookOf(t, &item)
	if meta.Code != "compacted" || meta.Level != noticeLevelInfo || content.Text != "Context compacted (27459 tokens before)" {
		t.Fatalf("boundary notice = %+v %+v", meta, content)
	}
	obs := feed(t, n, summaryLine)
	if len(obs.Records) != 0 || len(obs.Updates) != 1 {
		t.Fatalf("summary observation = %+v, want one update", obs)
	}
	up := obs.Updates[0]
	if err := transcript.ValidateUpdate(&up.Before, &up.After); err != nil {
		t.Fatal(err)
	}
	got := contentOf[transcript.NoticeContent](t, up.After.Content)
	if got.Text != "Context compacted (27459 tokens before)\n\nSummary: example" || up.After.ID != item.ID || up.After.Kind == transcript.UserMessage {
		t.Fatalf("updated notice = %+v", up.After)
	}
}

func TestCompactBoundaryWithoutTokenCountAndSummaryWithoutBoundary(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	item := oneRecord(t, feedRef(t, n, `{"type":"system","subtype":"compact_boundary","uuid":"u1"}`))
	if _, content := hookOf(t, &item); content.Text != "Context compacted" {
		t.Fatalf("text = %q", content.Text)
	}
	// A summary in another turn has no notice to extend: it creates one.
	n = normalizerInTurn()
	feedLine(t, n, compactBoundaryLine)
	n.BeginTurn("t2")
	created := oneRecord(t, feedRef(t, n, summaryLine))
	meta, content := hookOf(t, &created)
	if meta.Code != "compacted" || created.TurnID != "t2" || !strings.HasPrefix(content.Text, "Context compacted\n\nSummary") {
		t.Fatalf("created = %+v %+v", created, content)
	}
}

func TestCompactSummaryIsClippedAndNeverAUserMessage(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	huge := strings.Repeat("é", maxSummaryBytes)
	obs := feed(t, n, `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"`+huge+`"}]},"uuid":"u","isSynthetic":true}`)
	item := oneRecord(t, &obs)
	content := contentOf[transcript.NoticeContent](t, item.Content)
	if item.Kind != transcript.Notice || len(content.Text) > maxSummaryBytes+64 || strings.ContainsRune(content.Text, '�') {
		t.Fatalf("kind %s, text length %d", item.Kind, len(content.Text))
	}
}

func TestTaskEventsProduceNothing(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	for _, sub := range []string{"task_started", "task_notification"} {
		obs := feed(t, n, `{"type":"system","subtype":"`+sub+`","task_id":"x","uuid":"u"}`)
		if len(obs.Records) != 0 || len(obs.Updates) != 0 {
			t.Fatalf("%s produced %+v", sub, obs)
		}
	}
}

// compactEchoLine is the frame the CLI 2.1.336 recorded after /compact
// (claude-2.1.336-session1-compact, line 33): a replayed user message whose
// content is one bare string wrapped in the stdout tag.
const compactEchoLine = `{"type":"user","message":{"role":"user","content":"<local-command-stdout>Compacted</local-command-stdout>"},"session_id":"s","parent_tool_use_id":null,"uuid":"u-echo","isReplay":true,"local_command_run":{"command":"compact","args":""}}`

func TestCompactLocalStdoutEchoFoldsIntoTheCompactedNotice(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn()
	feedLine(t, n, compactBoundaryLine)
	feedLine(t, n, summaryLine)
	// Replayed and plain forms are both silent: the compacted notice says it.
	for _, line := range []string{
		compactEchoLine,
		strings.Replace(compactEchoLine, `"isReplay":true,`, "", 1),
	} {
		obs := feed(t, n, line)
		if len(obs.Records) != 0 || len(obs.Updates) != 0 {
			t.Fatalf("the compact echo produced %+v, want nothing", obs)
		}
	}
}

func TestLocalCommandStdoutEchoBecomesAQuietNotice(t *testing.T) {
	t.Parallel()
	for name, line := range map[string]string{
		"replayed": `{"type":"user","message":{"role":"user","content":"<local-command-stdout>Total cost: $0.01</local-command-stdout>"},"uuid":"u-c","isReplay":true}`,
		"plain":    `{"type":"user","message":{"role":"user","content":"<local-command-stdout>Total cost: $0.01</local-command-stdout>"},"uuid":"u-c"}`,
	} {
		obs := feed(t, normalizerInTurn(), line)
		item := oneRecord(t, &obs)
		meta, content := hookOf(t, &item)
		if item.Kind != transcript.Notice || meta.Code != noticeCodeLocalCommandOutput || meta.Level != noticeLevelInfo || content.Text != "Total cost: $0.01" {
			t.Errorf("%s: item = %+v %+v", name, meta, content)
		}
		if label, ok := vendor.UnsupportedNoticeLabel(obs.Records); ok {
			t.Errorf("%s: became notice(%s)", name, label)
		}
	}
	// Output with nothing to show adds no row.
	empty := `{"type":"user","message":{"role":"user","content":"<local-command-stdout></local-command-stdout>"},"uuid":"u-e"}`
	if obs := feed(t, normalizerInTurn(), empty); len(obs.Records) != 0 {
		t.Fatalf("empty output produced %+v", obs)
	}
}

// TestLocalCommandStdoutIsMatchedByStructureOnly keeps user text safe: a
// content array (how Fugue sends the user's own text) or a string that is not
// wholly the tagged output is never taken for a command's output.
func TestLocalCommandStdoutIsMatchedByStructureOnly(t *testing.T) {
	t.Parallel()
	for name, line := range map[string]string{
		"text block":  `{"type":"user","message":{"role":"user","content":[{"type":"text","text":"<local-command-stdout>x</local-command-stdout>"}]},"uuid":"a"}`,
		"prefix text": `{"type":"user","message":{"role":"user","content":"hello <local-command-stdout>x</local-command-stdout>"},"uuid":"b"}`,
		"no close":    `{"type":"user","message":{"role":"user","content":"<local-command-stdout>x"},"uuid":"c"}`,
		"trailing":    `{"type":"user","message":{"role":"user","content":"<local-command-stdout>x</local-command-stdout> more"},"uuid":"d"}`,
	} {
		obs := feed(t, normalizerInTurn(), line)
		for i := range obs.Records {
			item := &obs.Records[i]
			if item.Kind == transcript.Notice && metaOf[transcript.NoticeMetadata](t, item.Metadata).Code == noticeCodeLocalCommandOutput {
				t.Errorf("%s: taken for a local command output", name)
			}
		}
	}
}

// TestCompactFixtureHasNoUnsupportedRecord replays the recorded /compact
// session and checks no step, the echo included, is an unsupported notice.
func TestCompactFixtureHasNoUnsupportedRecord(t *testing.T) {
	t.Parallel()
	got := replay(t, "claude-2.1.336-session1-compact.jsonl")
	for i := range got.Steps {
		step := &got.Steps[i]
		if isUnsupportedNoticeMap(step.Item) || isUnsupportedNoticeMap(step.After) {
			t.Fatalf("line %d is an unsupported notice: %+v", step.Line, step)
		}
		if step.Line == 33 {
			t.Fatalf("the echo at line 33 produced a step: %+v", step)
		}
	}
}
