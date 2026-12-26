package workspacememory

import (
	"context"
	"database/sql"
	"log/slog"
	"maps"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func sortedKeys[V any](m map[string]V) []string {
	return slices.Sorted(maps.Keys(m))
}

// parityOp is one write of the script both hosts run.
type parityOp struct {
	Op           string        `json:"op"`
	Workspace    string        `json:"workspace"`
	ID           string        `json:"id"`
	Revision     uint64        `json:"revision"`
	Restore      uint64        `json:"restore"`
	Kind         Kind          `json:"kind"`
	Label        string        `json:"label"`
	Summary      string        `json:"summary"`
	Body         string        `json:"body"`
	Keywords     []string      `json:"keywords"`
	Anchors      []AnchorInput `json:"anchors"`
	Reason       string        `json:"reason"`
	SupersededBy string        `json:"superseded_by"`
	Author       Author        `json:"author"`
	Provenance   Provenance    `json:"provenance"`
	Error        string        `json:"error"`
}

type parityHit struct {
	ID        string    `json:"id"`
	Snippet   string    `json:"snippet"`
	Freshness Freshness `json:"freshness"`
	Score     float64   `json:"score"`
}

type parityQuery struct {
	Workspace      string      `json:"workspace"`
	Query          string      `json:"query"`
	Kind           Kind        `json:"kind"`
	IncludeInvalid bool        `json:"include_invalid"`
	Limit          int         `json:"limit"`
	Verified       *bool       `json:"verified"`
	Author         Author      `json:"author"`
	Validity       Validity    `json:"validity"`
	Approximate    bool        `json:"approximate"`
	Hits           []parityHit `json:"hits"`
}

type parityPack struct {
	Budget  int      `json:"budget"`
	Blocks  []string `json:"blocks"`
	Lines   []string `json:"lines"`
	Omitted int      `json:"omitted"`
}

type parityItem struct {
	ItemID  string       `json:"item_id"`
	EntryID string       `json:"entry_id"`
	Label   string       `json:"label"`
	Class   ImportClass  `json:"class"`
	Choice  ImportChoice `json:"choice"`
	Reason  string       `json:"reason"`
	LocalID string       `json:"local_id"`
}

type parityStore struct {
	Files    map[string]string  `json:"files"`
	Changed  map[string]string  `json:"changed"`
	Ops      []parityOp         `json:"ops"`
	Queries  []parityQuery      `json:"queries"`
	Packs    []parityPack       `json:"packs"`
	Export   string             `json:"export"`
	Import   string             `json:"import"`
	Items    []parityItem       `json:"items"`
	Choices  []ImportItemChoice `json:"choices"`
	Added    int                `json:"added"`
	Updated  int                `json:"updated"`
	Skipped  int                `json:"skipped"`
	Entries  []string           `json:"entries"`
	History  []string           `json:"history"`
	Indexed  []string           `json:"indexed"`
	Counts   map[string]int     `json:"counts"`
	RowsRead int                `json:"rows_read"`
}

const parityAnchorFile = "internal/app/memory.go"

// The words the script repeats.
const (
	parityChangingFile = "changes <here>.txt"
	parityOtherWS      = "ws-2"
	parityFirst        = "mem-1"
	parityEdited       = "mem-6"
	parityWord         = "auth"
	parityDatabase     = "database"
	parityVault        = "vault"
	paritySession      = "session"
	parityRole         = "lead"
	parityOld          = "old"
)

// parityTopics give each entry its words: English, Vietnamese with and without
// marks, and scripts without spaces. Long sentences stay English (C-08).
func parityTopics() []struct{ label, summary, body string } {
	return []struct{ label, summary, body string }{
		{testAuthLabel, "The host checks authorization in Go services.", "The host validates permissions in services because clients cannot be trusted."},
		{"kiến trúc máy chủ", "Kiến trúc máy chủ.", "Đăng nhập một lần. Phiên làm việc."},
		{"kien truc may chu", "Kien truc may chu.", "Dang nhap mot lan. Phien lam viec."},
		{"đăng nhập", "The login flow asks for \"mật khẩu\" once.", "The session keeps the token in memory until the vault locks."},
		{"test-pkg", "Run task test-pkg for one package.", "The task runner sets PKG=./internal/app and the race detector."},
		{"fugue_memory", "The fugue_memory tools read the workspace.", "Call fugue_memory_search before the write."},
		{"İstanbul", "The İstanbul office uses the same host.", "Straße und ΣΟΦΙΑ. 中文标签. 日本語テキスト."},
		{"release notes", "Release notes are written by hand.", strings.Repeat("The release checklist has one line for each step. ", 12) + "The last word is deployment."},
		{parityDatabase, "SQLite holds the entries and the index.", "The index uses trigram and unicode61 tokenizers."},
		{"quoting", "A query like \"a OR b\" NEAR(x y) col:umn x* is text.", "Nothing of it is syntax."},
		{parityVault, "The vault seals records with one key.", "A locked vault refuses every read of a sealed record."},
		{"events", "Events carry identifiers only.", "A subscriber reads the entry again after the event."},
	}
}

func paritySetup() []parityOp {
	var ops []parityOp
	add := func(ws string, kind Kind, author Author, label, summary, body string, keywords []string, anchors []AnchorInput) {
		prov := Provenance{Principal: testAppPrincipal}
		if author == AuthorAgent {
			prov = Provenance{Principal: paritySession, SessionID: "sess-<&>", Role: parityRole}
		}
		ops = append(ops, parityOp{Op: string(OpAdd), Workspace: ws, Kind: kind, Author: author, Label: label, Summary: summary, Body: body, Keywords: keywords, Anchors: anchors, Provenance: prov})
	}
	kinds := []Kind{KindDecision, KindPinned, KindFact, KindPinned, KindHowto, KindConvention, KindNote}
	anchored := []AnchorInput{{RootName: testMainRoot, RelPath: parityAnchorFile}}
	for i, topic := range parityTopics() {
		var anchors []AnchorInput
		if i%4 == 0 {
			anchors = anchored
		}
		if i%5 == 4 {
			anchors = []AnchorInput{{RootName: testMainRoot, RelPath: parityChangingFile}}
		}
		add(testWSID, kinds[i%len(kinds)], []Author{AuthorUser, AuthorAgent}[i%2], topic.label, topic.summary, topic.body, []string{"host", topic.label, "<&>"}[:i%3+1], anchors)
		add(testWSID, KindNote, AuthorAgent, topic.label+" second", "A second note on the same words: "+topic.label+".", topic.body, nil, nil)
	}
	add(parityOtherWS, KindFact, AuthorUser, testAuthLabel, "The other workspace checks authorization too.", "It is not visible from the first.", []string{parityWord, "<&>\u2028"}, nil)
	return ops
}

func parityChanges() []parityOp {
	app := Provenance{Principal: testAppPrincipal}
	return []parityOp{
		{Op: string(OpUpdate), Workspace: testWSID, ID: parityFirst, Revision: 1, Kind: KindDecision, Author: AuthorAgent, Label: testAuthLabel, Summary: "The host checks authorization on every request.", Body: "The host validates permissions before tools run.", Keywords: []string{parityWord}, Provenance: app},
		{Op: string(OpUpdate), Workspace: testWSID, ID: parityFirst, Revision: 1, Kind: KindDecision, Author: AuthorUser, Label: "stale", Summary: "The revision is stale.", Provenance: app},
		{Op: string(OpUpdate), Workspace: testWSID, ID: "mem-3", Revision: 1, Kind: KindPinned, Author: AuthorUser, Label: testAuthLabel, Summary: "The label is taken.", Provenance: app},
		{Op: string(OpUpdate), Workspace: parityOtherWS, ID: "mem-3", Revision: 1, Kind: KindPinned, Author: AuthorUser, Label: "elsewhere", Summary: "The entry is in another workspace.", Provenance: app},
		{Op: string(OpInvalidate), Workspace: testWSID, ID: "mem-2", Revision: 1, Author: AuthorUser, Reason: "the authorization moved", Provenance: app},
		{Op: string(OpInvalidate), Workspace: testWSID, ID: "mem-4", Revision: 1, Author: AuthorAgent, Reason: "replaced <by>\nanother", SupersededBy: parityFirst, Provenance: app},
		{Op: string(OpInvalidate), Workspace: testWSID, ID: parityEdited, Revision: 1, Author: AuthorUser, Reason: "wrong", Provenance: app},
		{Op: string(OpRestore), Workspace: testWSID, ID: parityEdited, Revision: 2, Restore: 1, Provenance: app},
		{Op: string(OpRestore), Workspace: testWSID, ID: parityEdited, Revision: 3, Restore: 9, Provenance: app},
		{Op: string(OpVerify), Workspace: testWSID, ID: "mem-7", Revision: 1, Provenance: app},
		{Op: string(OpVerify), Workspace: testWSID, ID: "missing", Revision: 1, Provenance: app},
		{Op: string(OpAdd), Workspace: testWSID, Kind: KindNote, Author: AuthorUser, Label: parityDatabase, Summary: "The label is taken.", Provenance: app},
	}
}

func parityQueries() []parityQuery {
	words := []string{
		parityWord, "host services", "kiến trúc", "kien truc", "KIẾN TRÚC", "may", "đăng nhập", "dang nhap", "mật khẩu",
		"PKG=./internal/app", "fugue_memory", "İSTANBUL", "istanbul", "strasse", "σοφια", "中文标签", "テキスト", "deployment",
		"\"a OR b\"", "NEAR(x y)", "col:umn x*", "^start -neg (", "athorization", "vualt seals", "zzzzqqq", "  ", "ab",
	}
	out := make([]parityQuery, 0, len(words))
	for _, q := range words {
		out = append(out, parityQuery{Workspace: testWSID, Query: q})
	}
	yes, no := true, false
	for _, q := range []string{parityWord, "kiến trúc"} {
		out = append(out,
			parityQuery{Workspace: testWSID, Query: q, IncludeInvalid: true, Limit: 30},
			parityQuery{Workspace: testWSID, Query: q, Validity: ValidityInvalid},
			parityQuery{Workspace: testWSID, Query: q, Validity: ValiditySuperseded},
			parityQuery{Workspace: testWSID, Query: q, Validity: ValidityValid, Limit: 1},
			parityQuery{Workspace: testWSID, Query: q, Verified: &yes, Limit: 100},
			parityQuery{Workspace: testWSID, Query: q, Verified: &no, Limit: 3},
			parityQuery{Workspace: testWSID, Query: q, Author: AuthorAgent},
			parityQuery{Workspace: testWSID, Query: q, Kind: KindPinned},
			parityQuery{Workspace: parityOtherWS, Query: q},
		)
	}
	return out
}

func runParityOp(ctx context.Context, env *testEnv, op *parityOp) error {
	env.clk.Advance(1001 * time.Millisecond)
	var err error
	switch op.Op {
	case string(OpAdd):
		_, err = env.store.Add(ctx, &AddInput{WorkspaceID: op.Workspace, Kind: op.Kind, Label: op.Label, Summary: op.Summary, Body: op.Body, Keywords: op.Keywords, Anchors: op.Anchors, Author: op.Author, Provenance: op.Provenance})
	case string(OpUpdate):
		_, err = env.store.Update(ctx, &UpdateInput{WorkspaceID: op.Workspace, ID: op.ID, ExpectedRevision: op.Revision, Kind: op.Kind, Label: op.Label, Summary: op.Summary, Body: op.Body, Keywords: op.Keywords, Anchors: op.Anchors, Author: op.Author, Provenance: op.Provenance})
	case string(OpInvalidate):
		_, err = env.store.Invalidate(ctx, &InvalidateInput{WorkspaceID: op.Workspace, ID: op.ID, ExpectedRevision: op.Revision, Reason: op.Reason, SupersededBy: op.SupersededBy, Author: op.Author, Provenance: op.Provenance})
	case string(OpRestore):
		_, err = env.store.Restore(ctx, &RestoreInput{WorkspaceID: op.Workspace, ID: op.ID, ExpectedRevision: op.Revision, RestoreRevision: op.Restore, Provenance: op.Provenance})
	case string(OpVerify):
		_, err = env.store.Verify(ctx, &VerifyInput{WorkspaceID: op.Workspace, ID: op.ID, ExpectedRevision: op.Revision, Provenance: op.Provenance})
	}
	return err
}

// dumpRows writes each row as its column values, so that both hosts compare the
// stored bytes.
func dumpRows(t *testing.T, db *sql.DB, query string) []string {
	t.Helper()
	rows, err := db.QueryContext(t.Context(), query)
	if err != nil {
		t.Fatal(err)
	}
	defer closeRows(t.Context(), slog.Default(), rows)
	var out []string
	for rows.Next() {
		var line string
		if err := rows.Scan(&line); err != nil {
			t.Fatal(err)
		}
		out = append(out, line)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return out
}

const (
	dumpEntries = `SELECT json_array(id, workspace_id, fts_rowid, kind, label, summary, body, keywords_json, anchors_json, author, verified, validity, invalid_reason, superseded_by, provenance_json, revision, updated_at) FROM workspace_memory_entries ORDER BY id`
	dumpHistory = `SELECT json_array(entry_id, workspace_id, revision, op, kind, label, summary, body, keywords_json, anchors_json, author, verified, validity, invalid_reason, superseded_by, provenance_json, session_id, written_at) FROM workspace_memory_history ORDER BY history_id`
	// dumpIndexed names the rows each index finds for a word all entries of a
	// workspace can hold.
	dumpIndexed = `SELECT json_array('words', rowid) FROM workspace_memory_fts_words WHERE workspace_memory_fts_words MATCH '"the"*' UNION ALL SELECT json_array('trigram', rowid) FROM workspace_memory_fts_trigram WHERE workspace_memory_fts_trigram MATCH '"the"'`
)

// rebuildIndex indexes the valid rows again. The SQLite of the Go driver keeps
// deleted rows in the statistics bm25 reads and the Rust one does not, so scores
// after an edit differ by the SQLite version and not by anything either host
// does: both sides rank over a fresh index here.
func rebuildIndex(t *testing.T, db *sql.DB) {
	t.Helper()
	for _, statement := range []string{
		`INSERT INTO workspace_memory_fts_words(workspace_memory_fts_words) VALUES('delete-all')`,
		`INSERT INTO workspace_memory_fts_trigram(workspace_memory_fts_trigram) VALUES('delete-all')`,
		`INSERT INTO workspace_memory_fts_words(rowid, label, keywords_json, summary, body) SELECT fts_rowid, label, keywords_json, summary, body FROM workspace_memory_entries WHERE validity = 'valid' ORDER BY fts_rowid`,
		`INSERT INTO workspace_memory_fts_trigram(rowid, label, keywords_json, summary, body) SELECT fts_rowid, label, keywords_json, summary, body FROM workspace_memory_entries WHERE validity = 'valid' ORDER BY fts_rowid`,
	} {
		if _, err := db.ExecContext(t.Context(), statement); err != nil {
			t.Fatal(err)
		}
	}
}

func parityImportFile(t *testing.T, env *testEnv) []byte {
	t.Helper()
	listed, err := env.store.List(t.Context(), ListFilter{WorkspaceID: testWSID})
	if err != nil {
		t.Fatal(err)
	}
	byID := map[string]Entry{}
	for i := range listed {
		byID[listed[i].ID] = listed[i]
	}
	same, newer, older, revived, clash := byID["mem-3"], byID["mem-5"], byID["mem-7"], byID["mem-2"], byID["mem-9"]
	newer.Summary, newer.UpdatedAt = "The file is newer than the workspace.", newer.UpdatedAt.Add(time.Hour)
	older.Summary, older.UpdatedAt = "The file is older than the workspace.", older.UpdatedAt.Add(-time.Hour)
	revived.Validity, revived.InvalidReason = ValidityValid, ""
	clash.Label = parityDatabase
	fresh := Entry{ID: "imp-1", Kind: KindNote, Label: "imported note", Summary: "This note is new.", Body: "It comes from the file.", Author: AuthorAgent, Validity: ValidityValid, Revision: 4, UpdatedAt: time.Unix(1_700_000_000, 0), Anchors: []Anchor{{RootName: testMainRoot, RelPath: parityAnchorFile, ContentHash: parityOld}, {RootName: "gone", RelPath: "x", ContentHash: parityOld}}}
	twin, taken, dead, dup, bad, long := fresh, fresh, fresh, fresh, fresh, fresh
	twin.ID = "imp-2"
	taken.ID, taken.Label = "imp-3", parityVault
	dead.ID, dead.Validity, dead.InvalidReason, dead.Label = "imp-4", ValiditySuperseded, parityOld, parityVault
	dup.Label = "another label"
	bad.ID, bad.Label = "imp-5", ""
	long.ID, long.Label, long.Kind, long.Body = "imp-6", "long pinned", KindPinned, strings.Repeat("a ", 1100)
	file, err := EncodeMemoryFile("source", env.clk.Now(), []Entry{same, newer, older, revived, clash, fresh, twin, taken, dead, dup, bad, long})
	if err != nil {
		t.Fatal(err)
	}
	return file
}

func parityImport(t *testing.T, env *testEnv, out *parityStore) {
	t.Helper()
	file := parityImportFile(t, env)
	out.Import = string(file)
	preview, err := env.store.PreviewImport(t.Context(), testWSID, file)
	if err != nil {
		t.Fatal(err)
	}
	for _, item := range preview.Items {
		p := parityItem{ItemID: item.ItemID, EntryID: item.EntryID, Label: item.Label, Class: item.Class, Choice: item.DefaultChoice, Reason: item.RejectReason}
		if item.Local != nil {
			p.LocalID = item.Local.ID
		}
		out.Items = append(out.Items, p)
		switch {
		case item.Class == ImportClassConflict && item.EntryID == "mem-7":
			out.Choices = append(out.Choices, ImportItemChoice{ItemID: item.ItemID, Choice: ImportChoiceKeepBoth})
		case item.Class == ImportClassLabelConflict && item.EntryID == "imp-3":
			out.Choices = append(out.Choices, ImportItemChoice{ItemID: item.ItemID, Choice: ImportChoiceRename, NewLabel: "vault from the file"})
		}
	}
	env.clk.Advance(time.Minute)
	result, err := env.store.ApplyImport(t.Context(), &ApplyImportInput{WorkspaceID: testWSID, Principal: testAppPrincipal, ImportFile: " notes <1>.md ", Preview: preview, Choices: out.Choices})
	if err != nil {
		t.Fatal(err)
	}
	out.Added, out.Updated, out.Skipped = result.Added, result.Updated, result.Skipped
}

// runParityScript makes the files, runs every write and records what each was
// refused with.
func runParityScript(t *testing.T, env *testEnv, out *parityStore) {
	t.Helper()
	for path, content := range out.Files {
		env.anchors.setFile(testMainRoot, path, []byte(content))
	}
	out.Ops = append(paritySetup(), parityChanges()...)
	for i := range out.Ops {
		if err := runParityOp(t.Context(), env, &out.Ops[i]); err != nil {
			_, out.Ops[i].Error = errcode.Expose(err)
		}
	}
	for path, content := range out.Changed {
		env.anchors.setFile(testMainRoot, path, []byte(content))
	}
}

func paritySearches(t *testing.T, env *testEnv) []parityQuery {
	t.Helper()
	queries := parityQueries()
	for at := range queries {
		q := &queries[at]
		invalidToo := q.IncludeInvalid || (q.Validity != "" && q.Validity != ValidityValid)
		resp, err := env.store.Search(t.Context(), &SearchInput{WorkspaceID: q.Workspace, Query: q.Query, Kind: q.Kind, IncludeInvalid: invalidToo, Limit: q.Limit, Verified: q.Verified, Author: q.Author, Validity: q.Validity})
		if err != nil {
			t.Fatalf("search %q: %v", q.Query, err)
		}
		q.Approximate = resp.Approximate
		for i := range resp.Results {
			r := &resp.Results[i]
			q.Hits = append(q.Hits, parityHit{ID: r.ID, Snippet: r.Snippet, Freshness: r.Freshness, Score: r.Score})
		}
	}
	return queries
}

func parityPacks(t *testing.T, env *testEnv) []parityPack {
	t.Helper()
	budgets := []int{1, 40, 120, 300, 700, 1200, 2000, 3000, OverviewBudgetBytes}
	packs := make([]parityPack, 0, len(budgets))
	for _, budget := range budgets {
		ov, err := env.store.overviewWithBudget(t.Context(), testWSID, budget)
		if err != nil {
			t.Fatal(err)
		}
		pack := parityPack{Budget: budget, Omitted: ov.OmittedCount}
		for _, b := range ov.Blocks {
			pack.Blocks = append(pack.Blocks, b.ID)
		}
		for _, l := range ov.IndexLines {
			pack.Lines = append(pack.Lines, l.ID)
		}
		packs = append(packs, pack)
	}
	return packs
}

// Over the unit budget: some sixty writes and searches in the Go SQLite driver,
// which the race detector slows down many times.
func TestStoreVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	env := newTestEnv(t, Config{MaxWritesPerSessionHour: 1000})
	out := parityStore{
		Files:   map[string]string{parityAnchorFile: "package app\n", parityChangingFile: "first\n"},
		Changed: map[string]string{parityChangingFile: "second\n"},
	}
	runParityScript(t, env, &out)
	rebuildIndex(t, env.db)
	out.Queries = paritySearches(t, env)
	out.Packs = parityPacks(t, env)
	exported, err := env.store.ExportMarkdown(ctx, testWSID, "Workspace: one")
	if err != nil {
		t.Fatal(err)
	}
	out.Export = string(exported)
	parityImport(t, env, &out)
	out.Entries = dumpRows(t, env.db, dumpEntries)
	out.History = dumpRows(t, env.db, dumpHistory)
	out.Indexed = dumpRows(t, env.db, dumpIndexed)
	out.RowsRead = len(out.Entries) + len(out.History)
	out.Counts, err = env.store.CountUnverifiedByWorkspace(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if out.RowsRead == 0 || len(out.Indexed) == 0 {
		t.Fatalf("nothing was stored: %d rows", out.RowsRead)
	}
	checkRustVector(t, "store.json", out)
}
