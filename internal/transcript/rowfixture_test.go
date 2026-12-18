package transcript

import (
	"strconv"
	"testing"
	"time"
)

// rowBuilderT numbers items so a test reads like a transcript.
type rowBuilderT struct{ n uint64 }

func (b *rowBuilderT) next() (string, uint64) {
	b.n++
	return strconv.FormatUint(b.n, 10), b.n
}

func (b *rowBuilderT) make(prefix string, kind Kind, edit func(*RowItem)) RowItem {
	id, seq := b.next()
	item := RowItem{ID: prefix + id, TurnID: "t1", Kind: kind, Sequence: seq, Revision: 1, Meta: RowMeta{Status: statusSucceeded}}
	if edit != nil {
		edit(&item)
	}
	return item
}

func (b *rowBuilderT) bash(turn string) RowItem {
	return b.make("b", ToolCall, func(i *RowItem) {
		i.TurnID, i.Meta.Tool, i.View.Input = turn, toolBash, cmdLS
	})
}

// empty is Claude's thinking block: a signature but no text, no duration.
func (b *rowBuilderT) empty() RowItem {
	return b.make("e", Reasoning, func(i *RowItem) { i.Meta.ReasoningState = statePlain })
}

func (b *rowBuilderT) thought(text string, edit func(*RowItem)) RowItem {
	return b.make("r", Reasoning, func(i *RowItem) {
		i.Meta.ReasoningState, i.Meta.DurationMillis, i.View.Text = statePlain, 4000, text
		if edit != nil {
			edit(i)
		}
	})
}

func (b *rowBuilderT) message() RowItem { return b.make("a", AssistantMessage, nil) }

func rowTypes(rows []Row) []string {
	out := make([]string, len(rows))
	for i := range rows {
		out[i] = rows[i].Type
	}
	return out
}

func mustTime(t *testing.T, text string) time.Time {
	t.Helper()
	parsed, err := time.Parse(time.RFC3339, text)
	if err != nil {
		t.Fatalf("bad test time %q: %v", text, err)
	}
	return parsed
}

func group(t *testing.T, row *Row) *Group {
	t.Helper()
	if row.Group == nil {
		t.Fatalf("row %q has no group", row.Key)
	}
	return row.Group
}

// Values the tests repeat.
const (
	cmdLS          = `{"command":"ls"}`
	cmdGoTest      = "go test ./..."
	toolBash       = "Bash"
	toolTask       = "Task"
	toolRead       = "Read"
	toolGrep       = "Grep"
	statusDenied   = "denied"
	outcomeUnknown = "unknown"
	outcomeTimeout = "timeout"
	outcomeOK      = "ok"
	modeStep       = "step"
	statePlain     = "plain"
	stateRedacted  = "redacted"
	avatarNone     = "none"
	labelRunning   = "Running"
	labelRan4      = "Ran 4 commands"
	typeGeneral    = "general-purpose"
	inputA         = `{"file_path":"a.go"}`
	idSubagent     = "toolu-sa-1"
	eventSession   = "SessionStart"
	hookOutput     = "{}\n"
	levelError     = "error"
	levelInfo      = "info"
	phaseDone      = "done"
	vendorClaude   = "claude"
	hookName       = "SessionStart · startup"
	titleExited    = "Claude exited"
	nameStreaming  = "streaming"
	taskOne        = "task-1"
)

const (
	titleExited1 = "Claude exited (code 1)"
	stderrTail   = "TypeError: boom\n  at f (x.js:1)"
)
