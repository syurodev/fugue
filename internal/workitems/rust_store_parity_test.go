package workitems

import (
	"context"
	"database/sql"
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
)

// rpStep is one step of an update of the checklist.
type rpStep struct {
	StepID  string `json:"step_id,omitempty"`
	Done    bool   `json:"done,omitempty"`
	Content string `json:"content"`
}

// rpOp is one call of the store, and what Go answered. The Rust test makes the
// same calls in the same order.
type rpOp struct {
	Op            string            `json:"op"`
	Workspace     string            `json:"workspace,omitempty"`
	WorkspaceName string            `json:"workspace_name,omitempty"`
	Prefix        string            `json:"prefix,omitempty"`
	Title         string            `json:"title,omitempty"`
	Status        string            `json:"status,omitempty"`
	Site          string            `json:"site,omitempty"`
	Key           string            `json:"key,omitempty"`
	Item          string            `json:"item,omitempty"`
	Rev           uint64            `json:"rev,omitempty"`
	Source        string            `json:"source,omitempty"`
	State         string            `json:"state,omitempty"`
	TargetKind    string            `json:"target_kind,omitempty"`
	TargetRef     string            `json:"target_ref,omitempty"`
	StatusName    string            `json:"status_name,omitempty"`
	FetchedAt     int64             `json:"fetched_at_ms,omitempty"`
	Assignee      string            `json:"assignee,omitempty"`
	Fields        map[string]string `json:"fields,omitempty"`
	Roots         []string          `json:"roots,omitempty"`
	Steps         []rpStep          `json:"steps,omitempty"`
	Markdown      string            `json:"markdown,omitempty"`
	Archived      bool              `json:"include_archived,omitempty"`
	View          string            `json:"view,omitempty"`
	Cursor        string            `json:"cursor,omitempty"`
	Limit         int               `json:"limit,omitempty"`
	After         int64             `json:"after,omitempty"`
	Advance       int64             `json:"advance_ms,omitempty"`
	// Repeat makes a long input: the title, the note or the one step, that
	// many times over, or with a content of many, that many steps.
	Repeat int             `json:"repeat,omitempty"`
	Error  string          `json:"error,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
}

type rpScript struct {
	Ops   []rpOp `json:"ops"`
	Reads []rpOp `json:"reads"`
}

type rpStore struct {
	Ops    []rpOp             `json:"ops"`
	Reads  []rpOp             `json:"reads"`
	Locked []rpOp             `json:"locked_reads"`
	Rows   map[string][][]any `json:"rows"`
}

// rpRoots has the roots named repo- in ws-1 and nothing elsewhere.
type rpRoots struct{}

func (rpRoots) HasRoot(_ context.Context, workspaceID, rootName string) (bool, error) {
	return workspaceID == testWS1 && strings.HasPrefix(rootName, "repo-"), nil
}

type rpHarness struct {
	db    *sql.DB
	vault *vault.Service
	clk   *clock.Fake
	store *Store
}

func newRPHarness(t *testing.T) *rpHarness {
	t.Helper()
	h := &rpHarness{db: openMigratedDB(t), vault: cheapvault.Unlocked(t), clk: clock.NewFake(time.Date(2026, 11, 29, 10, 0, 0, 0, time.UTC))}
	store, err := NewStore(h.db, h.vault, h.clk, ids.NewSequence("id"), rpRoots{}, nil)
	if err != nil {
		t.Fatal(err)
	}
	h.store = store
	return h
}

// run makes the operations and records what each answered.
func (h *rpHarness) run(t *testing.T, ops []rpOp) []rpOp {
	t.Helper()
	calls := h.calls(t)
	out := make([]rpOp, len(ops))
	for i := range ops {
		op := ops[i]
		call, known := calls[op.Op]
		if !known {
			t.Fatalf("unknown operation %q", op.Op)
		}
		result, err := call(t.Context(), rpExpand(&op))
		op.Error, op.Result = "", nil
		switch {
		case err != nil:
			op.Error = err.Error()
		case result != nil:
			raw, encErr := json.Marshal(result)
			if encErr != nil {
				t.Fatal(encErr)
			}
			op.Result = raw
		}
		out[i] = op
	}
	return out
}

// rpExpand is the operation with its long input written out.
func rpExpand(op *rpOp) *rpOp {
	out := *op
	if op.Repeat == 0 {
		return &out
	}
	out.Title = strings.Repeat(op.Title, op.Repeat)
	out.Markdown = strings.Repeat(op.Markdown, op.Repeat)
	switch {
	case len(op.Steps) == 0:
	case op.Steps[0].Content == "many":
		out.Steps = make([]rpStep, op.Repeat)
		for i := range out.Steps {
			out.Steps[i] = op.Steps[0]
		}
	default:
		out.Steps = []rpStep{{Content: strings.Repeat(op.Steps[0].Content, op.Repeat)}}
	}
	return &out
}

// rpCanonical drops what differs between two runs: the sealed bytes.
func rpCanonical(t *testing.T, value any) any {
	t.Helper()
	raw, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var out any
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatal(err)
	}
	rpStripSealed(out)
	return out
}

func rpStripSealed(value any) {
	switch v := value.(type) {
	case map[string]any:
		if _, ok := v["plain"]; ok {
			delete(v, "sealed")
		}
		for _, inner := range v {
			rpStripSealed(inner)
		}
	case []any:
		for _, inner := range v {
			rpStripSealed(inner)
		}
	}
}

func rpSame(t *testing.T, got, want any) bool {
	t.Helper()
	return reflect.DeepEqual(rpCanonical(t, got), rpCanonical(t, want))
}

// rpReadsLocked is the reads made after locking the vault.
func rpReadsLocked(reads []rpOp) []rpOp {
	return append([]rpOp{{Op: "lock"}}, reads...)
}

func rpGoStore(t *testing.T) rpStore {
	t.Helper()
	var script rpScript
	rpDecode(t, "script.json", &script)
	h := newRPHarness(t)
	out := rpStore{Ops: h.run(t, script.Ops), Reads: h.run(t, script.Reads), Rows: h.dump(t)}
	out.Locked = h.run(t, rpReadsLocked(script.Reads))
	return out
}

func TestStoreVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := rpGoStore(t)
	if rpUpdating() {
		rpWrite(t, "go_store.json", got)
		return
	}
	var want rpStore
	rpDecode(t, "go_store.json", &want)
	if !rpSame(t, got, want) {
		t.Fatal("go_store.json is out of date: run this test with -update-workitems-parity")
	}
	// The sealed bytes of the file still open to the plaintext beside them.
	h := newRPHarness(t)
	h.load(t, want.Rows)
	if !rpSame(t, h.dump(t), want.Rows) {
		t.Fatal("the rows of go_store.json do not read back")
	}
}

// The Rust test writes rows with its own store; Go reads them.
func TestGoReadsTheDatabaseTheRustStoreWrote(t *testing.T) {
	t.Parallel()
	var rust rpStore
	rpDecode(t, "rust_store.json", &rust)
	h := newRPHarness(t)
	h.load(t, rust.Rows)
	want := rpGoStore(t)
	if !rpSame(t, h.dump(t), want.Rows) {
		t.Fatal("the rows the Rust store wrote are not the rows Go writes")
	}
	var script rpScript
	rpDecode(t, "script.json", &script)
	if !rpSame(t, h.run(t, script.Reads), want.Reads) {
		t.Fatal("the reads of the Rust rows differ")
	}
	if !rpSame(t, h.run(t, rpReadsLocked(script.Reads)), want.Locked) {
		t.Fatal("the locked reads of the Rust rows differ")
	}
	rpReadsAClearedNote(t, h)
}

// A cleared note is an empty column in the Rust store.
func rpReadsAClearedNote(t *testing.T, h *rpHarness) {
	t.Helper()
	if err := h.vault.Unlock(t.Context(), redact.NewSecret(cheapvault.MasterPassword)); err != nil {
		t.Fatal(err)
	}
	if _, err := h.db.ExecContext(t.Context(), "UPDATE work_item_notes SET sealed = x''"); err != nil {
		t.Fatal(err)
	}
	item, err := h.store.GetWorkItem(t.Context(), "id-1")
	if err != nil || item.Note == nil || item.Note.Markdown != "" || item.Note.Revision == 0 {
		t.Fatalf("a cleared note: %+v, %v", item.Note, err)
	}
}
