package codex

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

func deltaLine(method, itemID, delta string) string {
	return `{"method":"` + method + `","params":{"threadId":"th-1","turnId":"t-1","itemId":"` + itemID + `","delta":"` + delta + `"}}`
}

// An agent message streams its accumulated text under the recorded item id;
// command output does not stream, and the accumulation is dropped once the
// item completes.
func TestStreamPartialAccumulatesAgentMessageText(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("sess-stream")
	n.BeginTurn("turn-1")
	start := feed(t, n, `{"method":"item/started","params":{"threadId":"th-1","turnId":"t-1","item":{"type":"agentMessage","id":"am-1","text":""}}}`)
	rec := oneRecord(t, &start)
	if rec.Kind != transcript.AssistantMessage {
		t.Fatalf("kind = %s", rec.Kind)
	}
	first := feed(t, n, deltaLine("item/agentMessage/delta", "am-1", "Hel"))
	second := feed(t, n, deltaLine("item/agentMessage/delta", "am-1", "lo"))
	if first.Partial == nil || second.Partial == nil {
		t.Fatal("agent message deltas must expose partials")
	}
	if second.Partial.ItemID != rec.ID || second.Partial.Text != "Hello" || first.Partial.Text != "Hel" {
		t.Fatalf("partials = %+v, %+v; recorded id %q", first.Partial, second.Partial, rec.ID)
	}
	if first.Partial.Kind != transcript.AssistantMessage {
		t.Fatalf("text kind = %s", first.Partial.Kind)
	}
	if obs := feed(t, n, deltaLine("item/commandExecution/outputDelta", "cmd-1", "out")); obs.Partial != nil {
		t.Fatalf("command output must not stream, got %+v", obs.Partial)
	}
	feed(t, n, `{"method":"item/completed","params":{"threadId":"th-1","turnId":"t-1","item":{"type":"agentMessage","id":"am-1","text":"Hello"}}}`)
	if _, left := n.deltas["am-1"]; left {
		t.Fatal("completed item left its accumulated deltas behind")
	}
}

// Reasoning summary and text deltas stream accumulated under the recorded
// reasoning item id with the reasoning kind, and the accumulation is dropped
// once the item completes.
func TestStreamPartialAccumulatesReasoningUnderTheRecordedItemID(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("sess-stream")
	n.BeginTurn("turn-1")
	start := feed(t, n, `{"method":"item/started","params":{"threadId":"th-1","turnId":"t-1","item":{"type":"reasoning","id":"rs-1","summary":[],"content":[]}}}`)
	rec := oneRecord(t, &start)
	first := feed(t, n, deltaLine("item/reasoning/summaryTextDelta", "rs-1", "step "))
	second := feed(t, n, deltaLine("item/reasoning/textDelta", "rs-1", "two"))
	if first.Partial == nil || second.Partial == nil {
		t.Fatal("reasoning deltas must expose partials")
	}
	if second.Partial.ItemID != rec.ID || second.Partial.Kind != transcript.Reasoning ||
		first.Partial.Text != "step " || second.Partial.Text != "step two" {
		t.Fatalf("partials = %+v, %+v; recorded id %q", first.Partial, second.Partial, rec.ID)
	}
	feed(t, n, `{"method":"item/completed","params":{"threadId":"th-1","turnId":"t-1","item":{"type":"reasoning","id":"rs-1","summary":["step two"],"content":[]}}}`)
	if _, left := n.deltas["rs-1"]; left {
		t.Fatal("completed reasoning left its accumulated deltas behind")
	}
}
