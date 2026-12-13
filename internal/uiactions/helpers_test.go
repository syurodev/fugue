package uiactions

import (
	"context"
	"encoding/json"
	"errors"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

const (
	wsA      = "ws-a"
	wsB      = "ws-b"
	sessA1   = "session-a1"
	sessA2   = "session-a2"
	sessA3   = "session-a3"
	sessB1   = "session-b1"
	knownKey = "known-secret-value-9f3a1c"

	fName        = "name"
	fHost        = "host"
	fPort        = "port"
	fMode        = "mode"
	fFlag        = "flag"
	fKeyPath     = "key_path"
	fJump        = "jump"
	bastionHost  = "bastion"
	screenForm   = "test.form"
	screenMS     = "m.s"
	wordPassword = "password"
	wordSecret   = "secret"
)

type fakeSessions struct{ byID map[string]SessionInfo }

func (f fakeSessions) Lookup(_ context.Context, id string) (SessionInfo, error) {
	info, ok := f.byID[id]
	if !ok {
		return SessionInfo{}, errcode.New(errcode.NotFound, "no such session")
	}
	return info, nil
}

type fakeWindows struct {
	mu      sync.Mutex
	windows map[string]int
	sent    map[string][][]byte
}

func (f *fakeWindows) Publish(workspaceID string, payload []byte) (int, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	n := f.windows[workspaceID]
	if n > 0 {
		f.sent[workspaceID] = append(f.sent[workspaceID], payload)
	}
	return n, nil
}

func (f *fakeWindows) payloads(ws string) [][]byte {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([][]byte(nil), f.sent[ws]...)
}

type fakeAudit struct {
	mu      sync.Mutex
	entries []AuditEntry
}

func (f *fakeAudit) Record(e *AuditEntry) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.entries = append(f.entries, *e)
}

func (f *fakeAudit) all() []AuditEntry {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]AuditEntry(nil), f.entries...)
}

type fakeRedactor struct{}

func (fakeRedactor) Redact(s string) string { return strings.ReplaceAll(s, knownKey, "[secret]") }

type fakeVault struct {
	mu     sync.Mutex
	locked bool
}

func (f *fakeVault) Locked() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.locked
}

func (f *fakeVault) set(locked bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.locked = locked
}

type fixture struct {
	svc     *Service
	clk     *clock.Fake
	windows *fakeWindows
	audit   *fakeAudit
	vault   *fakeVault
}

// savedItem is what the test item lookup knows: id to workspace and snapshot.
func savedItem(id string) (ws string, snap Snapshot, ok bool) {
	switch id {
	case "item-a":
		return wsA, Snapshot{fHost: "db.internal", "auth": "AGENT"}, true
	case "item-b":
		return wsB, Snapshot{fHost: "other.internal"}, true
	}
	return "", nil, false
}

func testScreen() Screen {
	return Screen{
		ID: screenForm, Title: "Test form", Module: moduleTest, ItemKind: "test_item", NeedsVault: true,
		Fields: []Field{
			{Name: fName, Type: TypeText, MaxBytes: 40},
			{Name: fHost, Type: TypeText, MaxBytes: 253, Host: true, Validate: func(v string) error {
				if strings.HasPrefix(v, "-") || strings.ContainsAny(v, " \t") {
					return errcode.New(errcode.InvalidArgument, "bad host")
				}
				return nil
			}},
			{Name: fPort, Type: TypeInt, Min: 1, Max: 65535},
			{Name: fMode, Type: TypeEnum, Enum: []string{"A", "B"}},
			{Name: fFlag, Type: TypeBool},
			{Name: fKeyPath, Type: TypePath, MaxBytes: 64},
			{Name: fJump, Type: TypeRef, Resolve: func(_ context.Context, ws, v string) error {
				if ws == wsA && v == bastionHost {
					return nil
				}
				if v == "boom" {
					return errcode.New(errcode.Unavailable, "store down")
				}
				return ErrNotResolved
			}},
		},
		Item: func(_ context.Context, ws, id string) (Snapshot, error) {
			itemWS, snap, ok := savedItem(id)
			if !ok || itemWS != ws {
				return nil, ErrNotVisible
			}
			return snap, nil
		},
		DraftValidator: func(d map[string]string, saved Snapshot) error {
			if d[fMode] == "B" && d[fHost] == "" && saved[fHost] == "" {
				return InvalidField(fMode)
			}
			return nil
		},
	}
}

func newFixture(t *testing.T) *fixture {
	t.Helper()
	f := &fixture{
		clk:     clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC)),
		windows: &fakeWindows{windows: map[string]int{wsA: 1, wsB: 1}, sent: map[string][][]byte{}},
		audit:   &fakeAudit{}, vault: &fakeVault{},
	}
	svc, err := New(&Options{
		Clock: f.clk, IDs: ids.NewSequence("req-"),
		Sessions: fakeSessions{byID: map[string]SessionInfo{
			sessA1: {WorkspaceID: wsA, Label: "claude #a1"}, sessA2: {WorkspaceID: wsA, Label: "codex #a2"}, sessA3: {WorkspaceID: wsA, Label: "agy #a3"},
			sessB1: {WorkspaceID: wsB, Label: "claude #b1"},
		}},
		Windows: f.windows, Auditor: f.audit, Redactor: fakeRedactor{}, Vault: f.vault,
	})
	if err != nil {
		t.Fatal(err)
	}
	f.svc = svc
	if err := svc.Registry().RegisterModule("test", []Screen{testScreen(), {ID: "test.list", Title: "List", Module: "test"}}); err != nil {
		t.Fatal(err)
	}
	return f
}

// wantCode fails the test unless err is a refusal with this code and field.
func wantCode(t *testing.T, err error, code Code, field string) {
	t.Helper()
	var refused *Error
	if !errors.As(err, &refused) {
		t.Fatalf("error = %v, want a refusal %s", err, code)
	}
	if refused.Code != code || refused.Field != field {
		t.Fatalf("refusal = %s/%q, want %s/%q", refused.Code, refused.Field, code, field)
	}
}

func decodeRequest(t *testing.T, payload []byte) Request {
	t.Helper()
	var r Request
	if err := json.Unmarshal(payload, &r); err != nil {
		t.Fatal(err)
	}
	return r
}
