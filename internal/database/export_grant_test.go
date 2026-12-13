package database

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	sqlGrantRows = "SELECT grant_rows"
	oldContent   = "old\n"
)

func grantFixture(t *testing.T) (*fixture, string, string) {
	t.Helper()
	f := newFixture(t)
	sess := f.openSession(f.sessionConn("a").ID)
	f.scripted(sqlGrantRows, exportRows([]Value{{Kind: KindInt, Int: 1}, {Kind: KindText, Text: "fixture-note"}}))
	return f, sess.ID, filepath.Join(t.TempDir(), "grant.csv")
}

func (f *fixture) register(sessID, path string) ExportGrant {
	f.t.Helper()
	g, err := f.svc.RegisterExportGrant(f.t.Context(), &ExportGrantInput{SessionID: sessID, WorkspaceID: testWS, Owner: testOwner, Path: path})
	if err != nil {
		f.t.Fatalf("register: %v", err)
	}
	return g
}

func (f *fixture) spend(sessID, owner, token string) error {
	f.t.Helper()
	_, err := f.svc.ExportResult(f.t.Context(), &ExportInput{SessionID: sessID, WorkspaceID: testWS, SQL: sqlGrantRows, Format: FormatCSV, GrantToken: token, Owner: owner})
	return err
}

func wantGrantInvalid(t *testing.T, err error) {
	t.Helper()
	if errcode.CodeOf(err) != errcode.DatabaseExportGrantInvalid {
		t.Fatalf("error = %v, want %s", err, errcode.DatabaseExportGrantInvalid)
	}
}

func wantNoFile(t *testing.T, path string) {
	t.Helper()
	if _, err := os.Lstat(path); !os.IsNotExist(err) {
		t.Fatalf("%s exists after a refused export: %v", path, err)
	}
	wantNoTempFiles(t, filepath.Dir(path))
}

func TestExportGrantIsSingleUse(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	g := f.register(sess, path)
	if len(g.Token) != 64 || !g.Expires.Equal(f.clk.Now().Add(ExportGrantTTL)) || g.Exists {
		t.Fatalf("grant = %+v", g)
	}
	if err := f.spend(sess, testOwner, g.Token); err != nil {
		t.Fatal(err)
	}
	if got := readFile(t, path); got != "id,note\n1,fixture-note\n" {
		t.Fatalf("file = %q", got)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	wantGrantInvalid(t, f.spend(sess, testOwner, g.Token))
	wantNoFile(t, path)
}

func TestExportGrantRefusesWhatIsNotAGrant(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	g := f.register(sess, path)
	forged := strings.Repeat("0", len(g.Token))
	for name, token := range map[string]string{"missing": "", "forged": forged, "path": path, "prefix": g.Token[:32]} {
		wantGrantInvalid(t, f.spend(sess, testOwner, token))
		wantNoFile(t, path)
		t.Log(name)
	}
	// A refused attempt does not burn the real grant.
	if err := f.spend(sess, testOwner, g.Token); err != nil {
		t.Fatalf("the real token after refused ones: %v", err)
	}
}

func TestExportGrantExpires(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	g := f.register(sess, path)
	f.clk.Advance(ExportGrantTTL - time.Second)
	if _, err := f.svc.grants.lookup(g.Token, testOwner, sess, testWS, f.clk.Now()); err != nil {
		t.Fatalf("one second before the end: %v", err)
	}
	f.clk.Advance(time.Second)
	wantGrantInvalid(t, f.spend(sess, testOwner, g.Token))
	wantNoFile(t, path)
	if n := len(f.svc.grants.m); n != 0 {
		t.Fatalf("%d grants held after expiry", n)
	}
}

func TestExportGrantIsBoundToConnectionSessionAndWorkspace(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	other := f.openSession(f.sessionConn("b").ID)
	g := f.register(sess, path)

	wantGrantInvalid(t, f.spend(sess, "conn-2", g.Token))
	wantGrantInvalid(t, f.spend(other.ID, testOwner, g.Token))
	if _, err := f.svc.grants.lookup(g.Token, testOwner, sess, "ws-other", f.clk.Now()); errcode.CodeOf(err) != errcode.DatabaseExportGrantInvalid {
		t.Fatalf("another workspace: %v", err)
	}
	wantNoFile(t, path)
	if err := f.spend(sess, testOwner, g.Token); err != nil {
		t.Fatalf("the owner after the foreign attempts: %v", err)
	}
}

func TestRegisterExportGrantChecksItsInput(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	ctx := t.Context()
	if _, err := f.svc.RegisterExportGrant(ctx, &ExportGrantInput{SessionID: sess, WorkspaceID: testWS, Path: path}); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("no owner: %v", err)
	}
	if _, err := f.svc.RegisterExportGrant(ctx, &ExportGrantInput{SessionID: "nope", WorkspaceID: testWS, Owner: testOwner, Path: path}); errcode.CodeOf(err) != errcode.DatabaseSessionNotFound {
		t.Fatalf("unknown session: %v", err)
	}
	for _, bad := range []string{"", "relative.csv", "/nonexistent-fixture-dir/x.csv", filepath.Dir(path) + "/../x.csv"} {
		if _, err := f.svc.RegisterExportGrant(ctx, &ExportGrantInput{SessionID: sess, WorkspaceID: testWS, Owner: testOwner, Path: bad}); errcode.CodeOf(err) != errcode.DatabaseExportPathInvalid {
			t.Fatalf("path %q: %v", bad, err)
		}
	}
}

// One spend rule: a refused export for an existing file still spends the grant,
// as the hostlink ledger does, so a retry needs a new dialog.
func TestExportGrantIsSpentByARefusalForAnExistingFile(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	if err := os.WriteFile(path, []byte(oldContent), 0o600); err != nil {
		t.Fatal(err)
	}
	g := f.register(sess, path)
	if !g.Exists {
		t.Fatal("the grant does not say the file exists")
	}
	err := f.spend(sess, testOwner, g.Token)
	if errcode.CodeOf(err) != errcode.DatabaseExportExists || readFile(t, path) != oldContent {
		t.Fatalf("without overwrite: %v, file %q", err, readFile(t, path))
	}
	wantGrantInvalid(t, f.spend(sess, testOwner, g.Token))
	if readFile(t, path) != oldContent {
		t.Fatalf("file = %q", readFile(t, path))
	}
}

// The renderer's overwrite flag is not the gate: the dialog's word, which main
// records on the grant, is.
func TestExportOverwriteNeedsTheDialogsConfirmation(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	if err := os.WriteFile(path, []byte(oldContent), 0o600); err != nil {
		t.Fatal(err)
	}
	ctx := t.Context()
	overwrite := func(token string) error {
		_, err := f.svc.ExportResult(ctx, &ExportInput{SessionID: sess, WorkspaceID: testWS, SQL: sqlGrantRows, Format: FormatCSV, GrantToken: token, Owner: testOwner, Overwrite: true})
		return err
	}
	refused := f.register(sess, path)
	if err := overwrite(refused.Token); errcode.CodeOf(err) != errcode.DatabaseExportExists || readFile(t, path) != oldContent {
		t.Fatalf("overwrite on a grant the dialog did not confirm: %v, file %q", err, readFile(t, path))
	}
	confirmed, err := f.svc.RegisterExportGrant(ctx, &ExportGrantInput{SessionID: sess, WorkspaceID: testWS, Owner: testOwner, Path: path, OverwriteAllowed: true})
	if err != nil {
		t.Fatal(err)
	}
	if err := overwrite(confirmed.Token); err != nil || readFile(t, path) != "id,note\n1,fixture-note\n" {
		t.Fatalf("overwrite on a confirmed grant: %v, file %q", err, readFile(t, path))
	}
}

// A path that changed after the dialog is checked again at write time.
func TestExportGrantRechecksThePathAtWriteTime(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	g := f.register(sess, path)
	if err := os.Mkdir(path, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := f.spend(sess, testOwner, g.Token); errcode.CodeOf(err) != errcode.DatabaseExportPathInvalid {
		t.Fatalf("a directory at the path: %v", err)
	}
}

func TestExportGrantsAreBounded(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	for range maxExportGrants {
		f.register(sess, path)
	}
	if _, err := f.svc.RegisterExportGrant(t.Context(), &ExportGrantInput{SessionID: sess, WorkspaceID: testWS, Owner: testOwner, Path: path}); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("the 65th grant: %v", err)
	}
	f.clk.Advance(ExportGrantTTL)
	f.register(sess, path)
}

// The lock hook of the vault drops every grant: removing the clear in the
// service's guard makes this fail.
func TestVaultLockDropsExportGrants(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	f.register(sess, path)
	if n := len(f.svc.grants.m); n != 1 {
		t.Fatalf("%d grants before the lock", n)
	}
	f.vault.Lock()
	f.svc.grants.mu.Lock()
	n := len(f.svc.grants.m)
	f.svc.grants.mu.Unlock()
	if n != 0 {
		t.Fatalf("%d grants held after the vault locked", n)
	}
}

func TestExportOmitHeader(t *testing.T) {
	t.Parallel()
	f, sess, path := grantFixture(t)
	if _, err := f.exportTo(sess, path, &ExportInput{SQL: sqlGrantRows, Format: FormatCSV, OmitHeader: true}); err != nil {
		t.Fatal(err)
	}
	if got := readFile(t, path); got != "1,fixture-note\n" {
		t.Fatalf("csv = %q", got)
	}
	tsv := filepath.Join(filepath.Dir(path), "g.tsv")
	if _, err := f.exportTo(sess, tsv, &ExportInput{SQL: sqlGrantRows, Format: FormatTSV, OmitHeader: true}); err != nil || readFile(t, tsv) != "1\tfixture-note\n" {
		t.Fatalf("tsv = %q, %v", readFile(t, tsv), err)
	}
	if _, err := f.exportTo(sess, filepath.Join(filepath.Dir(path), "g.json"), &ExportInput{SQL: sqlGrantRows, Format: FormatJSON, OmitHeader: true}); errcode.CodeOf(err) != errcode.DatabaseExportInvalid {
		t.Fatalf("json without header: %v", err)
	}
}
