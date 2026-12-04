package agy

import "testing"

func chunkLine(kind, text string) string {
	return `{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"` + kind + `","messageId":"mid-1","content":{"type":"text","text":"` + text + `"}}}}`
}

// Assistant chunks stream the accumulated text under the recorded item id;
// thought chunks do not stream.
func TestStreamPartialAccumulatesAssistantTextAndDropsThoughts(t *testing.T) {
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
	thought, err := n.Normalize([]byte(chunkLine("agent_thought_chunk", "hmm")))
	if err != nil {
		t.Fatal(err)
	}
	if thought.Partial != nil {
		t.Fatalf("thoughts must not stream, got %+v", thought.Partial)
	}
}
