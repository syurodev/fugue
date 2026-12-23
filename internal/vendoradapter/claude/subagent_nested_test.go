package claude

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
)

const testSubagentID = "sa-1"

func TestNestedSubagentFullTranscriptAndEditFileChange(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	feedLine(t, n, toolUseLine(testSubagentID, toolAgent, `{"subagent_type":"Explore","description":"inspect"}`))

	obs := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-sub-1","model":"claude-haiku-5-5","content":[{"type":"thinking","thinking":"Checking files"},{"type":"text","text":"Reading main.go"},{"type":"tool_use","id":"child-edit-1","name":"Edit","input":{"file_path":"main.go","old_string":"a","new_string":"b"}}]}}`)
	if len(obs.Records) != 3 {
		t.Fatalf("records = %d, want 3 (thinking, text, tool_use)", len(obs.Records))
	}
	if meta := metaOf[transcript.ReasoningMetadata](t, obs.Records[0].Metadata); meta.TaskID != testSubagentID {
		t.Fatalf("reasoning task_id = %q, want %s", meta.TaskID, testSubagentID)
	}
	if meta := metaOf[transcript.AssistantMessageMetadata](t, obs.Records[1].Metadata); meta.TaskID != testSubagentID {
		t.Fatalf("assistant task_id = %q, want %s", meta.TaskID, testSubagentID)
	}
	if meta := metaOf[transcript.ToolCallMetadata](t, obs.Records[2].Metadata); meta.TaskID != testSubagentID || meta.ToolName != toolEdit {
		t.Fatalf("tool_call meta = %+v, want Edit with task_id %s", meta, testSubagentID)
	}

	resObs := feed(t, n, `{"type":"user","parent_tool_use_id":"sa-1","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"child-edit-1","content":"ok","is_error":false}]}}`)
	if len(resObs.Updates) != 1 || len(resObs.Records) != 1 {
		t.Fatalf("tool_result updates=%d records=%d, want 1 and 1", len(resObs.Updates), len(resObs.Records))
	}
	if meta := metaOf[transcript.ToolCallMetadata](t, resObs.Updates[0].After.Metadata); meta.TaskID != testSubagentID || meta.Status != toolSucceeded {
		t.Fatalf("updated tool meta = %+v, want succeeded with %s", meta, testSubagentID)
	}
	if meta := metaOf[transcript.FileChangeMetadata](t, resObs.Records[0].Metadata); meta.TaskID != testSubagentID {
		t.Fatalf("file_change task_id = %q, want %s", meta.TaskID, testSubagentID)
	}
}

func TestNestedSubagentRecursiveAndLeadIsolation(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	feedLine(t, n, toolUseLine("sa-root", toolAgent, `{"subagent_type":"Explore","description":"root"}`))
	feedLine(t, n, `{"type":"assistant","parent_tool_use_id":"sa-root","session_id":"s","message":{"id":"m-1","content":[{"type":"tool_use","id":"sa-child","name":"Agent","input":{"description":"nested"}}]}}`)

	grand := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-child","session_id":"s","message":{"id":"m-2","content":[{"type":"tool_use","id":"bash-1","name":"Bash","input":{"command":"ls"}}]}}`)
	if grand.Subagent == nil || grand.Subagent.ParentItemID != "sa-root" {
		t.Fatalf("grandchild subagent = %+v, want ParentItemID=sa-root", grand.Subagent)
	}
	if len(grand.Records) != 1 {
		t.Fatalf("grandchild records = %d, want 1", len(grand.Records))
	}
	if meta := metaOf[transcript.ToolCallMetadata](t, grand.Records[0].Metadata); meta.TaskID != "sa-root" {
		t.Fatalf("grandchild task_id = %q, want sa-root", meta.TaskID)
	}

	// Unknown nested frame type must not emit unsupported_event notice or mutate lead state.
	quiet := feed(t, n, `{"type":"stream_event","parent_tool_use_id":"sa-root","event":{"type":"ping"}}`)
	if len(quiet.Records) != 0 || len(quiet.Updates) != 0 || n.vendorTurn != "" {
		t.Fatalf("quiet nested frame leaked records=%d updates=%d vendorTurn=%q", len(quiet.Records), len(quiet.Updates), n.vendorTurn)
	}
}

func TestNestedToolUseRawRefIsItsOwnFrame(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	feedLine(t, n, toolUseLine(testSubagentID, toolAgent, `{"description":"x"}`))
	obs := feed(t, n, `{"type":"assistant","uuid":"frame-uuid-1","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-2","content":[{"type":"tool_use","id":"child-bash","name":"Bash","input":{"command":"true"}}]}}`)
	if len(obs.Records) != 1 || obs.Records[0].RawRef != "frame-uuid-1" {
		t.Fatalf("records = %+v, want one tool_call with RawRef frame-uuid-1", obs.Records)
	}
}

func TestNestedToolOnlyFramesRecordTheModelOnTheSubagent(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	feedLine(t, n, toolUseLine(testSubagentID, toolAgent, `{"description":"x","model":"opus"}`))

	synthetic := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-0","model":"<synthetic>","content":[]}}`)
	if len(synthetic.Updates) != 0 {
		t.Fatalf("a placeholder is no model: %+v", synthetic.Updates)
	}
	first := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-1","model":"claude-haiku-5-5","content":[{"type":"tool_use","id":"sa-child","name":"Agent","input":{"description":"nested"}}]}}`)
	if len(first.Updates) != 1 {
		t.Fatalf("updates = %d, want the subagent item's revision", len(first.Updates))
	}
	if meta := metaOf[transcript.SubagentMetadata](t, first.Updates[0].After.Metadata); meta.ModelID != "claude-haiku-5-5" {
		t.Fatalf("model = %q", meta.ModelID)
	}
	again := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-2","model":"claude-haiku-5-5","content":[{"type":"tool_use","id":"b-1","name":"Bash","input":{"command":"ls"}}]}}`)
	if len(again.Updates) != 0 {
		t.Fatalf("an unchanged model revises nothing, got %+v", again.Updates)
	}
	changed := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-1","session_id":"s","message":{"id":"m-3","model":"claude-sonnet-5-5","content":[{"type":"text","text":"done"}]}}`)
	if len(changed.Updates) != 1 {
		t.Fatalf("a changed model revises the item, got %+v", changed.Updates)
	}
}

func TestADeeperSubagentsModelIsNotItsParents(t *testing.T) {
	t.Parallel()
	n := NewNormalizer("s")
	n.BeginTurn("turn-1")
	feedLine(t, n, toolUseLine("sa-root", toolAgent, `{"description":"root"}`))
	feedLine(t, n, `{"type":"assistant","parent_tool_use_id":"sa-root","session_id":"s","message":{"id":"m-1","content":[{"type":"tool_use","id":"sa-child","name":"Agent","input":{"description":"nested"}}]}}`)
	deeper := feed(t, n, `{"type":"assistant","parent_tool_use_id":"sa-child","session_id":"s","message":{"id":"m-2","model":"claude-opus-5","content":[{"type":"tool_use","id":"b-1","name":"Bash","input":{"command":"ls"}}]}}`)
	if len(deeper.Updates) != 0 {
		t.Fatalf("a nested subagent's model is not the run's: %+v", deeper.Updates)
	}
}
