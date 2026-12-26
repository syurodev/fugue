package workitems

import (
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"os"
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

const (
	rustGoStoreFile   = "../../core/crates/workitems/testdata/go_store.json"
	rustRustStoreFile = "../../core/crates/workitems/testdata/rust_store.json"
)

// rpStep is one step of an update_steps operation.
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
	Error         string            `json:"error,omitempty"`
	Result        json.RawMessage   `json:"result,omitempty"`
}

type rpStore struct {
	Ops    []rpOp             `json:"ops"`
	Reads  []rpOp             `json:"reads"`
	Locked []rpOp             `json:"locked_reads"`
	Rows   map[string][][]any `json:"rows"`
}

// rpRoots has the roots repo-a and repo-b in ws-1 and nothing elsewhere.
type rpRoots struct{}

func (rpRoots) HasRoot(_ context.Context, workspaceID, rootName string) (bool, error) {
	return workspaceID == "ws-1" && strings.HasPrefix(rootName, "repo-"), nil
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

func rpMillis(at time.Time) int64 { return at.UnixMilli() }

func rpOptional(at *time.Time) any {
	if at == nil {
		return nil
	}
	return at.UnixMilli()
}

func rpSnapshotView(s *Snapshot) any {
	if s == nil {
		return nil
	}
	fields := map[string]string{}
	for k, v := range s.Fields {
		fields[k] = v
	}
	return map[string]any{
		"source": s.Source, "status_name": s.StatusName, "status_category": s.StatusCategory,
		"fetched_at_ms": rpMillis(s.FetchedAt), "title": s.Title, "assignee": s.Assignee, "fields": fields,
	}
}

func rpLinkView(l *Link) map[string]any {
	return map[string]any{
		"link_id": l.LinkID, "item_id": l.ItemID, "target_kind": l.TargetKind, "target_ref": l.TargetRef,
		"source": l.Source, "state": l.State, "first_at_ms": rpMillis(l.FirstAt), "last_at_ms": rpMillis(l.LastAt),
	}
}

func rpSummaryView(s *WorkItemSummary) map[string]any {
	return map[string]any{
		"item_id": s.ItemID, "kind": s.Kind, "external_key": s.ExternalKey, "external_site": s.ExternalSite,
		"board_key": s.BoardKey, "workspace_id": s.WorkspaceID, "status": s.StatusCategory,
		"archived_at_ms": rpOptional(s.ArchivedAt), "revision": s.Revision, "created_at_ms": rpMillis(s.CreatedAt),
		"updated_at_ms": rpMillis(s.UpdatedAt), "vault_locked": s.VaultLocked, "title": s.Title,
		"snapshot": rpSnapshotView(s.Snapshot),
	}
}

func rpItemView(w *WorkItem) map[string]any {
	view := rpSummaryView(&WorkItemSummary{
		ItemID: w.ItemID, Kind: w.Kind, ExternalKey: w.ExternalKey, ExternalSite: w.ExternalSite, BoardKey: w.BoardKey,
		WorkspaceID: w.WorkspaceID, StatusCategory: w.StatusCategory, ArchivedAt: w.ArchivedAt, Revision: w.Revision,
		CreatedAt: w.CreatedAt, UpdatedAt: w.UpdatedAt, VaultLocked: w.VaultLocked, Title: w.Title, Snapshot: w.Snapshot,
	})
	links := []any{}
	for i := range w.Links {
		links = append(links, rpLinkView(&w.Links[i]))
	}
	steps := []any{}
	for _, s := range w.Steps {
		steps = append(steps, map[string]any{"step_id": s.StepID, "position": s.Position, "done": s.Done, "content": s.Content})
	}
	view["roots"] = append([]string{}, w.Roots...)
	view["links"], view["steps"], view["note"] = links, steps, nil
	if w.Note != nil {
		view["note"] = map[string]any{"revision": w.Note.Revision, "markdown": w.Note.Markdown}
	}
	return view
}

func rpSummaries(items []WorkItemSummary) []any {
	out := []any{}
	for i := range items {
		out = append(out, rpSummaryView(&items[i]))
	}
	return out
}

func rpRefs(refs []ItemRefMatch) []any {
	out := []any{}
	for _, r := range refs {
		out = append(out, map[string]any{"item_id": r.ItemID, "workspace_id": r.WorkspaceID, "external_site": r.ExternalSite})
	}
	return out
}

func (h *rpHarness) item(w WorkItem, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	return rpItemView(&w), nil
}

func (h *rpHarness) link(l Link, err error) (any, error) {
	if err != nil {
		return nil, err
	}
	return rpLinkView(&l), nil
}

// call makes one operation and returns the view of its answer.
func (h *rpHarness) call(t *testing.T, op *rpOp) (any, error) {
	t.Helper()
	ctx := t.Context()
	s := h.store
	switch op.Op {
	case "advance":
		h.clk.Advance(time.Duration(op.Advance) * time.Millisecond)
		return nil, nil
	case "lock":
		h.vault.Lock()
		return nil, nil
	case "unlock":
		return nil, h.vault.Unlock(ctx, redact.NewSecret(cheapvault.MasterPassword))
	case "create_local":
		return h.item(s.CreateLocalItem(ctx, &CreateLocalInput{
			WorkspaceID: op.Workspace, WorkspaceName: op.WorkspaceName, KeyPrefixOverride: op.Prefix,
			Title: op.Title, StatusCategory: StatusCategory(op.Status),
		}))
	case "jira":
		item, created, err := s.GetOrCreateJiraItem(ctx, op.Workspace, op.Site, op.Key)
		if err != nil {
			return nil, err
		}
		return map[string]any{"created": created, "item": rpItemView(&item)}, nil
	case "snapshot":
		return nil, s.UpsertSnapshot(ctx, op.Item, &Snapshot{
			Source: SnapshotSource(op.Source), StatusName: op.StatusName, StatusCategory: StatusCategory(op.Status),
			FetchedAt: time.UnixMilli(op.FetchedAt).UTC(), Title: op.Title, Assignee: op.Assignee, Fields: op.Fields,
		})
	case "link":
		return h.link(s.LinkItem(ctx, &LinkInput{
			ItemID: op.Item, TargetKind: LinkTargetKind(op.TargetKind), TargetRef: op.TargetRef,
			Source: LinkSource(op.Source), State: LinkState(op.State),
		}))
	case "dismiss":
		return h.link(s.DismissLink(ctx, DismissInput{ItemID: op.Item, TargetKind: LinkTargetKind(op.TargetKind), TargetRef: op.TargetRef}))
	case "roots":
		return h.item(s.SetRoots(ctx, op.Item, op.Rev, op.Roots))
	case "steps":
		steps := make([]StepInput, len(op.Steps))
		for i, step := range op.Steps {
			steps[i] = StepInput(step)
		}
		return h.item(s.UpdateSteps(ctx, op.Item, op.Rev, steps))
	case "note":
		note, err := s.UpdateNote(ctx, op.Item, op.Rev, op.Markdown)
		if err != nil {
			return nil, err
		}
		return map[string]any{"revision": note.Revision, "markdown": note.Markdown}, nil
	case "status":
		return h.item(s.SetLocalStatus(ctx, op.Item, op.Rev, StatusCategory(op.Status)))
	case "archive":
		return h.item(s.ArchiveWorkItem(ctx, op.Item, op.Rev))
	case "restore":
		return h.item(s.RestoreWorkItem(ctx, op.Item, op.Rev))
	case "pr_updated":
		return nil, s.RecordPRUpdated(ctx, op.Item)
	}
	return h.read(ctx, t, op)
}

func (h *rpHarness) read(ctx context.Context, t *testing.T, op *rpOp) (any, error) {
	t.Helper()
	s := h.store
	switch op.Op {
	case "get":
		return h.item(s.GetWorkItem(ctx, op.Item))
	case "list":
		page, err := s.ListWorkItemsPage(ctx, &ListFilter{
			WorkspaceID: op.Workspace, IncludeArchived: op.Archived, StatusCategory: StatusCategory(op.Status),
			View: ListView(op.View), Cursor: op.Cursor, Limit: op.Limit,
		})
		if err != nil {
			return nil, err
		}
		return map[string]any{"items": rpSummaries(page.Items), "next_cursor": page.NextCursor}, nil
	case "walk":
		pages := []any{}
		filter := ListFilter{IncludeArchived: op.Archived, Limit: op.Limit}
		for {
			page, err := s.ListWorkItemsPage(ctx, &filter)
			if err != nil {
				return nil, err
			}
			pages = append(pages, map[string]any{"items": rpSummaries(page.Items), "next_cursor": page.NextCursor})
			if filter.Cursor = page.NextCursor; filter.Cursor == "" {
				return pages, nil
			}
		}
	case "topic":
		snap, err := s.TopicSnapshot(ctx)
		if err != nil {
			return nil, err
		}
		return map[string]any{"items": rpSummaries(snap.Items), "sequence": snap.Sequence, "vault_locked": snap.VaultLocked}, nil
	case "changes":
		changes, err := s.ChangesSince(ctx, op.After)
		if err != nil {
			return nil, err
		}
		out := []any{}
		for _, c := range changes {
			out = append(out, map[string]any{"sequence": c.Sequence, "item_id": c.ItemID, "workspace_id": c.WorkspaceID, "kind": c.Kind, "at_ms": rpMillis(c.At)})
		}
		return out, nil
	case "board":
		b, err := s.GetBoard(ctx, op.Workspace)
		if err != nil {
			return nil, err
		}
		return map[string]any{"workspace_id": b.WorkspaceID, "key_prefix": b.KeyPrefix, "next_number": b.NextNumber, "revision": b.Revision}, nil
	case "find_local":
		refs, err := s.FindLocalByKey(ctx, op.Workspace, op.Key)
		if err != nil {
			return nil, err
		}
		return rpRefs(refs), nil
	case "find_jira":
		refs, err := s.FindJiraByKey(ctx, op.Key)
		if err != nil {
			return nil, err
		}
		return rpRefs(refs), nil
	case "known":
		known, err := s.KnownProjects(ctx, []string{"CFG"})
		if err != nil {
			return nil, err
		}
		out := map[string]bool{}
		for _, p := range []string{"CFG", "AB", "OPS", "NOPE"} {
			out[p] = known.Has(p)
		}
		return out, nil
	}
	return nil, errors.New("unknown operation " + op.Op)
}

// run makes the operations and records what each answered.
func (h *rpHarness) run(t *testing.T, ops []rpOp) []rpOp {
	t.Helper()
	out := make([]rpOp, len(ops))
	for i := range ops {
		op := ops[i]
		result, err := h.call(t, &op)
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

var rpTables = []struct{ name, columns, order, record string }{
	{"work_items", "item_id, kind, external_key, external_site, board_key, workspace_id, status_category, archived_at, revision, created_at, updated_at, sealed", "item_id", "workitems.item"},
	{"work_item_roots", "item_id, root_name", "item_id, root_name", ""},
	{"work_item_snapshots", "item_id, source, status_name, status_category, fetched_at, sealed", "item_id", "workitems.snapshot"},
	{"work_item_links", "link_id, item_id, target_kind, target_ref, source, state, first_at, last_at", "link_id", ""},
	{"work_item_steps", "step_id, item_id, position, done, sealed", "step_id", "workitems.step"},
	{"work_item_notes", "item_id, revision, sealed", "item_id", "workitems.note"},
	{"work_item_boards", "workspace_id, key_prefix, next_number, revision", "workspace_id", ""},
	{"work_item_events", "seq, item_id, workspace_id, kind, at", "seq", ""},
}

// dump reads every row; a sealed column is its bytes and its plaintext. The
// record id of a sealed column is the first column of its row.
func (h *rpHarness) dump(t *testing.T) map[string][][]any {
	t.Helper()
	out := map[string][][]any{}
	for _, table := range rpTables {
		rows, err := h.db.QueryContext(t.Context(), "SELECT "+table.columns+" FROM "+table.name+" ORDER BY "+table.order)
		if err != nil {
			t.Fatal(err)
		}
		names := strings.Split(table.columns, ", ")
		out[table.name] = [][]any{}
		for rows.Next() {
			values := make([]any, len(names))
			into := make([]any, len(names))
			for i := range values {
				into[i] = &values[i]
			}
			if err := rows.Scan(into...); err != nil {
				t.Fatal(err)
			}
			if names[len(names)-1] == "sealed" {
				sealed, _ := values[len(names)-1].([]byte)
				plain := []byte{}
				if len(sealed) > 0 {
					id, _ := values[0].(string)
					if plain, err = h.vault.OpenRecord(vault.RecordBinding{RecordType: table.record, RecordID: id, KeyID: "v1"}, sealed); err != nil {
						t.Fatalf("open %s of %s: %v", id, table.name, err)
					}
				}
				values[len(names)-1] = map[string]any{"sealed": base64.StdEncoding.EncodeToString(sealed), "plain": string(plain)}
			}
			out[table.name] = append(out[table.name], values)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		if err := rows.Close(); err != nil {
			t.Fatal(err)
		}
	}
	return out
}

// load writes rows into an empty database.
func (h *rpHarness) load(t *testing.T, rows map[string][][]any) {
	t.Helper()
	for _, table := range rpTables {
		marks := strings.TrimSuffix(strings.Repeat("?, ", len(strings.Split(table.columns, ", "))), ", ")
		for _, row := range rows[table.name] {
			values := make([]any, len(row))
			for i, value := range row {
				switch v := value.(type) {
				case map[string]any:
					text, _ := v["sealed"].(string)
					sealed, err := base64.StdEncoding.DecodeString(text)
					if err != nil {
						t.Fatal(err)
					}
					values[i] = append([]byte{}, sealed...)
				case float64:
					values[i] = int64(v)
				default:
					values[i] = v
				}
			}
			if _, err := h.db.ExecContext(t.Context(), "INSERT INTO "+table.name+" ("+table.columns+") VALUES ("+marks+")", values...); err != nil {
				t.Fatal(err)
			}
		}
	}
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
	var strip func(any)
	strip = func(v any) {
		switch v := v.(type) {
		case map[string]any:
			if _, ok := v["plain"]; ok {
				delete(v, "sealed")
			}
			for _, inner := range v {
				strip(inner)
			}
		case []any:
			for _, inner := range v {
				strip(inner)
			}
		}
	}
	strip(out)
	return out
}

func rpRead(t *testing.T, path string) rpStore {
	t.Helper()
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var out rpStore
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func rpGoStore(t *testing.T) rpStore {
	t.Helper()
	h := newRPHarness(t)
	out := rpStore{Ops: h.run(t, rpScript()), Reads: h.run(t, rpReads()), Rows: h.dump(t)}
	out.Locked = h.run(t, append([]rpOp{{Op: "lock"}}, rpReads()...))
	return out
}

func TestStoreVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := rpGoStore(t)
	if *updateRustVectors {
		if err := os.WriteFile(rustGoStoreFile, rpEncode(t, got), 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want := rpRead(t, rustGoStoreFile)
	if !reflect.DeepEqual(rpCanonical(t, got), rpCanonical(t, want)) {
		t.Fatalf("%s is out of date: run this test with -update-workitems-parity", rustGoStoreFile)
	}
	// The sealed bytes of the file still open to the plaintext beside them.
	h := newRPHarness(t)
	h.load(t, want.Rows)
	if !reflect.DeepEqual(rpCanonical(t, h.dump(t)), rpCanonical(t, want.Rows)) {
		t.Fatalf("the rows of %s do not read back", rustGoStoreFile)
	}
}

// The Rust test writes rows with its own store; Go reads them.
func TestGoReadsTheDatabaseTheRustStoreWrote(t *testing.T) {
	t.Parallel()
	rust := rpRead(t, rustRustStoreFile)
	h := newRPHarness(t)
	h.load(t, rust.Rows)
	want := rpGoStore(t)
	if !reflect.DeepEqual(rpCanonical(t, h.dump(t)), rpCanonical(t, want.Rows)) {
		t.Fatal("the rows the Rust store wrote are not the rows Go writes")
	}
	for name, reads := range map[string][]rpOp{"unlocked": want.Reads, "locked": want.Locked} {
		calls := rpReads()
		if name == "locked" {
			calls = append([]rpOp{{Op: "lock"}}, calls...)
		}
		if got := h.run(t, calls); !reflect.DeepEqual(rpCanonical(t, got), rpCanonical(t, reads)) {
			t.Fatalf("%s reads of the Rust rows differ", name)
		}
	}
	// A cleared note is an empty column in the Rust store.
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
