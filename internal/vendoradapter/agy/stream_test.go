package agy

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

func chunkLine(kind, text string) string {
	return `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"` + kind + `","messageId":"mid-1","content":{"type":"text","text":"` + text + `"}}}}`
}

// Assistant chunks stream the accumulated text under the recorded item id
// with the assistant kind.
func TestStreamPartialAccumulatesAssistantText(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s1")
	n.BeginTurn("t1", "")
	first, err := n.Normalize([]byte(chunkLine("agent_message_chunk", "Hel")))
	if err != nil {
		t.Fatal(err)
	}
	second, err := n.Normalize([]byte(chunkLine("agent_message_chunk", "lo")))
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Records) != 1 || first.Partial == nil || second.Partial == nil {
		t.Fatalf("first=%+v second=%+v", first, second)
	}
	if first.Partial.ItemID != first.Records[0].ID || second.Partial.ItemID != first.Records[0].ID {
		t.Fatalf("partial ids %q, %q != recorded id %q", first.Partial.ItemID, second.Partial.ItemID, first.Records[0].ID)
	}
	if first.Partial.Text != "Hel" || second.Partial.Text != "Hello" {
		t.Fatalf("accumulated text = %q then %q", first.Partial.Text, second.Partial.Text)
	}
	if first.Partial.Kind != transcript.AssistantMessage {
		t.Fatalf("text kind = %s", first.Partial.Kind)
	}
}

// Thought chunks stream accumulated under the recorded reasoning item id with
// the reasoning kind.
func TestStreamPartialAccumulatesThoughtsAsReasoning(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s1")
	n.BeginTurn("t1", "")
	first, err := n.Normalize([]byte(chunkLine("agent_thought_chunk", "hm")))
	if err != nil {
		t.Fatal(err)
	}
	second, err := n.Normalize([]byte(chunkLine("agent_thought_chunk", "m")))
	if err != nil {
		t.Fatal(err)
	}
	if len(first.Records) != 1 || first.Records[0].Kind != transcript.Reasoning || first.Partial == nil || second.Partial == nil {
		t.Fatalf("first=%+v second=%+v", first, second)
	}
	if first.Partial.ItemID != first.Records[0].ID || second.Partial.ItemID != first.Records[0].ID {
		t.Fatalf("partial ids %q, %q != recorded id %q", first.Partial.ItemID, second.Partial.ItemID, first.Records[0].ID)
	}
	if second.Partial.Kind != transcript.Reasoning || first.Partial.Text != "hm" || second.Partial.Text != "hmm" {
		t.Fatalf("partials = %+v, %+v", first.Partial, second.Partial)
	}
}
