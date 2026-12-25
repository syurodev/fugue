package main

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The tests below run the Go vendor store and the Rust one (FUG-604) on the
// same operations, through the vendorstore_probe example of
// core/crates/vendorstore.

func vendorTestTime() time.Time { return time.Date(2026, 12, 25, 8, 0, 0, 120_000_000, time.UTC) }

const (
	mainID, otherID, goneID                 = "main", "other", "gone"
	parityVendor, parityAccount, parityRole = "parity-vendor", "parity-account", "parity-role"
	opPolicy                                = "policy"
)

// vendorOp is one call on either store; the probe reads it as Go writes it.
type vendorOp struct {
	Op       string
	Session  *vendorstore.Session
	ID       string
	Expected int64
	Events   []*vendorstore.Event
	Mode     string
}

func createOp(session *vendorstore.Session) vendorOp {
	return vendorOp{Op: "create", Session: session}
}

func appendOp(id string, expected int64, events ...*vendorstore.Event) vendorOp {
	return vendorOp{Op: "append", ID: id, Expected: expected, Events: events}
}

func vendorItem(eventType, id, kind string, revision int64, meta *vendorstore.ItemMetadata, content string) *vendorstore.Event {
	item := &vendorstore.Item{ID: id, TurnID: "t1", Kind: kind, Revision: revision, Metadata: *meta}
	if content != "" {
		item.Content, item.Raw = []byte("content "+content), []byte("raw "+content)
	}
	return &vendorstore.Event{Type: eventType, Item: item}
}

// firstOps covers every event type, every projection and the refusals.
func firstOps() []vendorOp {
	ops := append(creationOps(), itemOps()...)
	ops = append(ops, turnOps()...)
	return append(ops, refusalOps()...)
}

// oddText needs every escape Go writes into JSON.
const oddText = "model<&>\u2028\"\\\x01é"

func paritySession(id, state string) *vendorstore.Session {
	return &vendorstore.Session{ID: id, Vendor: parityVendor, AccountID: parityAccount, Role: parityRole, State: state}
}

func creationOps() []vendorOp {
	main := &vendorstore.Session{
		ID: mainID, Vendor: parityVendor, AccountID: parityAccount, Role: parityRole, State: vendorstore.StateStarting,
		TeamID: "team", TaskID: "task", ResumeHandle: "resume-0", ProcessPID: 7, ProcessStartToken: "boot:1",
		ProcessScopeUnit: "unit", WorkspaceID: "ws", WorkspaceRoot: "/work", Model: "m0", Effort: "high",
		Branch: "feat/x", WorktreePath: "/work/tree",
	}
	return []vendorOp{
		createOp(main),
		createOp(paritySession(otherID, vendorstore.StateReady)),
		createOp(paritySession(goneID, vendorstore.StateReady)),
	}
}

func itemOps() []vendorOp {
	const recorded = vendorstore.TranscriptItemRecorded
	return []vendorOp{
		appendOp(mainID, 1,
			&vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: "t1", State: vendorstore.StateRunning},
			&vendorstore.Event{Type: vendorstore.UsageObserved, Payload: []byte("usage payload")},
			&vendorstore.Event{Type: vendorstore.UsageObserved, Payload: []byte{}, Title: "A title <with> & marks"},
			vendorItem(recorded, "say", vendorstore.KindAssistantMessage, 0, &vendorstore.ItemMetadata{Model: oddText}, "say"),
			vendorItem(recorded, "call", vendorstore.KindToolCall, 0,
				&vendorstore.ItemMetadata{Tool: "shell", Status: vendorstore.ToolRunning}, "call"),
			vendorItem(recorded, "run", vendorstore.KindSubagent, 0,
				&vendorstore.ItemMetadata{Status: vendorstore.ToolRunning, TaskID: "sub", Background: true, StepCount: 2}, "run"),
			vendorItem(recorded, "child", vendorstore.KindToolCall, 0,
				&vendorstore.ItemMetadata{Status: vendorstore.ToolPending, TaskID: "sub"}, ""),
			vendorItem(recorded, "cost", vendorstore.KindUsage, 0,
				&vendorstore.ItemMetadata{InputTokens: 10, OutputTokens: 3, CacheTokens: 1, Cost: 1.5e-7}, ""),
			vendorItem(recorded, "quota", vendorstore.KindQuota, 0,
				&vendorstore.ItemMetadata{Account: "a", Window: "5h", Used: 1.1408639999999999, ResetAt: "2026-12-25T10:00:00Z"}, ""),
			vendorItem(recorded, "ask", vendorstore.KindApproval, 0,
				&vendorstore.ItemMetadata{RequestKind: "exec"}, "ask"),
			vendorItem(recorded, "note", vendorstore.KindNotice, 0, &vendorstore.ItemMetadata{
				Level: "warning", Code: "scan", FindingCount: 2, FindingFiles: 1, ScanIncomplete: true,
				ContentTruncated: true, OriginalContentBytes: 900,
			}, "note"),
		),
	}
}

func turnOps() []vendorOp {
	const updated = vendorstore.TranscriptItemUpdated
	exit, model, effort := 0, oddText, ""
	return []vendorOp{
		appendOp(mainID, 12,
			vendorItem(updated, "call", vendorstore.KindToolCall, 1, &vendorstore.ItemMetadata{
				Tool: "shell", Status: vendorstore.ToolSucceeded, ExitCode: &exit, DurationMillis: 12,
			}, "call done")),
		appendOp(mainID, 13,
			&vendorstore.Event{Type: vendorstore.ApprovalRequested, State: vendorstore.StateAwaitingApproval},
			&vendorstore.Event{Type: vendorstore.ApprovalDecided, State: vendorstore.StateRunning},
			&vendorstore.Event{
				Type: vendorstore.VendorSessionStateChanged, PermissionMode: "acceptEdits", Model: &model, Effort: &effort,
				ProcessPID: 8, ProcessStartToken: "boot:2", ResumeHandle: "resume-1",
			},
			&vendorstore.Event{Type: vendorstore.QuotaObserved, State: vendorstore.StateWaiting, WaitingReason: vendorstore.WaitingQuota},
			&vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: "t1", Outcome: vendorstore.OutcomeFailed, FailureCode: "boom"},
			&vendorstore.Event{
				Type: vendorstore.VendorTurnStarted, TurnOrigin: vendorstore.TurnOriginVendor,
				TurnID: "vendor-0193b3a0-0000-7000-8000-000000000001",
			},
		),
		{Op: opPolicy, ID: mainID, Expected: 0, Mode: vendorstore.ApprovalAsk},
	}
}

func refusalOps() []vendorOp {
	const updated = vendorstore.TranscriptItemUpdated
	return []vendorOp{
		// Refusals write nothing.
		{Op: opPolicy, ID: mainID, Expected: 0, Mode: vendorstore.ApprovalFull},
		appendOp(mainID, 1, &vendorstore.Event{Type: vendorstore.UsageObserved}),
		appendOp("nobody", 1, &vendorstore.Event{Type: vendorstore.UsageObserved}),
		appendOp(mainID, 19, &vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: "t1", Outcome: vendorstore.OutcomeCompleted}),
		appendOp(mainID, 19, vendorItem(updated, "nothing", vendorstore.KindPlan, 1, &vendorstore.ItemMetadata{}, "")),
		appendOp(mainID, 19, vendorItem(updated, "call", vendorstore.KindToolCall, 1, &vendorstore.ItemMetadata{}, "")),
		appendOp(mainID, 19, &vendorstore.Event{Type: "Nonsense"}),
		appendOp(otherID, 1, &vendorstore.Event{Type: vendorstore.VendorProcessExited, Payload: []byte("exit")}),
		appendOp(otherID, 2, &vendorstore.Event{
			Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopUnknown, CloseReason: "host_stopped",
		}),
		appendOp(otherID, 3, &vendorstore.Event{Type: vendorstore.UsageObserved}),
		appendOp(goneID, 1, &vendorstore.Event{Type: vendorstore.UsageObserved, Payload: []byte("to be shredded")}),
		{Op: "purge", ID: goneID},
		appendOp(goneID, 2, &vendorstore.Event{Type: vendorstore.UsageObserved}),
		createOp(paritySession(goneID, vendorstore.StateReady)),
	}
}

// secondOps goes on top of what the other host wrote: its keys, sequences,
// revisions and closed sessions.
func secondOps() []vendorOp {
	return []vendorOp{
		appendOp(mainID, 19,
			vendorItem(vendorstore.TranscriptItemUpdated, "call", vendorstore.KindToolCall, 2,
				&vendorstore.ItemMetadata{Status: vendorstore.ToolSucceeded}, "call again")),
		appendOp(otherID, 3, &vendorstore.Event{Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateStarting}),
		appendOp(otherID, 4, &vendorstore.Event{
			Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopUnknown,
		}),
		{Op: "prove", ID: otherID},
		{Op: "recover"},
		appendOp(mainID, 20, &vendorstore.Event{Type: vendorstore.UsageObserved, Payload: []byte("after recovery")}),
	}
}

// goVendor is the Go vendor store over dataDir with its vault unlocked.
func goVendor(t *testing.T, dataDir string) (*vendorstore.Store, func()) {
	t.Helper()
	db := openGoStore(t, dataDir)
	service := goVault(t, db)
	if err := service.Unlock(t.Context(), redact.NewSecret(cheapvault.MasterPassword)); err != nil {
		t.Fatalf("Unlock: %v", err)
	}
	store, err := vendorstore.New(t.Context(), db.DB(), service, clock.NewFake(vendorTestTime()), nil)
	if err != nil {
		t.Fatalf("vendorstore.New: %v", err)
	}
	return store, func() {
		if err := store.Close(); err != nil {
			t.Fatalf("close the vendor store: %v", err)
		}
		closeGoStore(t, db)
	}
}

func applyGo(t *testing.T, store *vendorstore.Store, op *vendorOp) string {
	t.Helper()
	var sequence int64
	var err error
	switch op.Op {
	case "create":
		session := *op.Session
		err = store.CreateSession(t.Context(), &session)
	case "append":
		sequence, err = store.AppendBatch(t.Context(), op.ID, op.Expected, op.Events)
	case opPolicy:
		err = store.UpdatePolicy(t.Context(), op.ID, op.Expected, op.Mode)
	case "purge":
		err = store.PurgeSession(t.Context(), op.ID)
	case "recover":
		_, err = store.Recover(t.Context())
	case "prove":
		err = store.ProveClosedStop(t.Context(), op.ID)
	default:
		t.Fatalf("unknown operation %q", op.Op)
	}
	code := "ok"
	if err != nil {
		code, sequence = string(errcode.CodeOf(err)), 0
	}
	return fmt.Sprintf("result %s %d", code, sequence)
}

func runGo(t *testing.T, dataDir string, ops []vendorOp) []string {
	t.Helper()
	store, done := goVendor(t, dataDir)
	defer done()
	results := make([]string, len(ops))
	for i := range ops {
		results[i] = applyGo(t, store, &ops[i])
	}
	return results
}

func startVendorProbe(t *testing.T, bin, dataDir string) *storageProbe {
	t.Helper()
	return startStorageProbe(t, bin, dataDir,
		strconv.FormatInt(vendorTestTime().UnixNano(), 10), cheapvault.MasterPassword)
}

func runRust(t *testing.T, bin, dataDir string, ops []vendorOp) []string {
	t.Helper()
	probe := startVendorProbe(t, bin, dataDir)
	probe.line(t)
	results := make([]string, 0, len(ops))
	for i := range ops {
		raw, err := json.Marshal(&ops[i])
		if err != nil {
			t.Fatalf("marshal operation %d: %v", i, err)
		}
		results = append(results, probe.run(t, "apply "+string(raw))...)
	}
	probe.close(t)
	return results
}

// vendorTables is every vendor row in dataDir. The probe dumps both hosts'
// directories, since only the owner of a table has SQL for it.
func vendorTables(t *testing.T, bin, dataDir string) []string {
	t.Helper()
	probe := startVendorProbe(t, bin, dataDir)
	probe.line(t)
	rows := probe.run(t, "tables")
	probe.close(t)
	db := openGoStore(t, dataDir)
	defer closeGoStore(t, db)
	assertHealthy(t, db)
	return rows
}

func decodedJSON(t *testing.T, value any) any {
	t.Helper()
	raw, ok := value.([]byte)
	if !ok {
		var err error
		if raw, err = json.Marshal(value); err != nil {
			t.Fatalf("marshal: %v", err)
		}
	}
	var out any
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}
	return out
}

func rustView(t *testing.T, bin, dataDir string) any {
	t.Helper()
	probe := startVendorProbe(t, bin, dataDir)
	probe.line(t)
	out := probe.run(t, "view")
	probe.close(t)
	if len(out) != 1 {
		t.Fatalf("view printed %d lines", len(out))
	}
	return decodedJSON(t, []byte(out[0]))
}

func TestRustVendorStoreWritesTheRowsGoWritesAndEachReadsTheOther(t *testing.T) {
	t.Parallel()
	bin := testutil.BuildCoreExample(t, filepath.Join("..", "..", "core"), "fugue-vendorstore", "vendorstore_probe", false)
	goDir, rustDir := filepath.Join(t.TempDir(), "Fugue"), filepath.Join(t.TempDir(), "Fugue")
	for _, dir := range []string{goDir, rustDir} {
		db := openGoStore(t, dir)
		cheapvault.Save(t, vault.NewSQLKeyringStore(db.DB()))
		closeGoStore(t, db)
	}
	compare := func(stage string) {
		t.Helper()
		if diff := cmp.Diff(vendorTables(t, bin, goDir), vendorTables(t, bin, rustDir)); diff != "" {
			t.Fatalf("%s: rows (-Go host's directory +Rust host's):\n%s", stage, diff)
		}
		want := goView(t, goDir)
		for name, got := range map[string]any{
			"Go reading what Rust wrote": goView(t, rustDir),
			"Rust reading what Go wrote": rustView(t, bin, goDir),
			"Rust reading its own":       rustView(t, bin, rustDir),
		} {
			if diff := cmp.Diff(want, got); diff != "" {
				t.Fatalf("%s: %s (-want +got):\n%s", stage, name, diff)
			}
		}
	}

	first := firstOps()
	want := runGo(t, goDir, first)
	if diff := cmp.Diff(want, runRust(t, bin, rustDir, first)); diff != "" {
		t.Fatalf("results (-Go +Rust):\n%s", diff)
	}
	compare("first writes")

	// Each host goes on in the other's directory.
	second := secondOps()
	want = runRust(t, bin, goDir, second)
	if diff := cmp.Diff(want, runGo(t, rustDir, second)); diff != "" {
		t.Fatalf("results of the second writes (-Rust +Go):\n%s", diff)
	}
	for _, result := range want {
		if !strings.HasPrefix(result, "result ok ") {
			t.Fatalf("a second write failed: %v", want)
		}
	}
	compare("second writes")
}
