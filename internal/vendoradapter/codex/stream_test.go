package codex

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

func deltaLine(method, itemID, delta string) string {
	return `{"method":"` + method + `","params":{"threadId":"th-1","turnId":"t-1","itemId":"` + itemID + `","delta":"` + delta + `"}}`
}

// An agent message streams its accumulated text under the recorded item id;
// command output and reasoning deltas do not stream, and the accumulation is
// dropped once the item completes.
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
	for _, line := range []string{
		deltaLine("item/commandExecution/outputDelta", "cmd-1", "out"),
		deltaLine("item/reasoning/textDelta", "rs-1", "why"),
	} {
		if obs := feed(t, n, line); obs.Partial != nil {
			t.Fatalf("%s must not stream, got %+v", line, obs.Partial)
		}
	}
	feed(t, n, `{"method":"item/completed","params":{"threadId":"th-1","turnId":"t-1","item":{"type":"agentMessage","id":"am-1","text":"Hello"}}}`)
	if _, left := n.deltas["am-1"]; left {
		t.Fatal("completed item left its accumulated deltas behind")
	}
}
