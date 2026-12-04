package claude

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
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
		obs := feed(t, normalizerInTurn("t1"), line)
		if len(obs.Records) != 1 {
			t.Errorf("%s: want one unsupported notice, got %+v", name, obs)
		}
	}
}

// normalizerInTurn builds a normalizer with an active turn.
func normalizerInTurn(turn string) *Normalizer {
	n := NewNormalizer("s")
	n.BeginTurn(turn)
	return n
}

func TestCompactBoundaryThenSummaryExtendsTheSameNotice(t *testing.T) {
	t.Parallel()
	n := normalizerInTurn("t1")
	item := oneRecord(t, feedRef(t, n, compactBoundaryLine))
	meta, content := hookOf(t, &item)
	if meta.Code != "compacted" || meta.Level != "info" || content.Text != "Context compacted (27459 tokens before)" {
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
	n := normalizerInTurn("t1")
	item := oneRecord(t, feedRef(t, n, `{"type":"system","subtype":"compact_boundary","uuid":"u1"}`))
	if _, content := hookOf(t, &item); content.Text != "Context compacted" {
		t.Fatalf("text = %q", content.Text)
	}
	// A summary in another turn has no notice to extend: it creates one.
	n = normalizerInTurn("t1")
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
	n := normalizerInTurn("t1")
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
	n := normalizerInTurn("t1")
	for _, sub := range []string{"task_started", "task_notification"} {
		obs := feed(t, n, `{"type":"system","subtype":"`+sub+`","task_id":"x","uuid":"u"}`)
		if len(obs.Records) != 0 || len(obs.Updates) != 0 {
			t.Fatalf("%s produced %+v", sub, obs)
		}
	}
}
