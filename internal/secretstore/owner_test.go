package secretstore

import (
	"bytes"
	"database/sql"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/storage"
)

const ownedCanary = "owned-canary-passphrase-13579"

func putOwned(t *testing.T, f *secretFixture, owner Owner, name string) Meta {
	t.Helper()
	meta, err := f.store.PutOwnedSecret(t.Context(), owner, ScopeGlobal, "", name, "internal", []byte(ownedCanary))
	if err != nil {
		t.Fatalf("PutOwnedSecret(%s, %s): %v", owner, name, err)
	}
	return meta
}

// FUG-298: an owned record is invisible to every public read path, yet the
// redactor still learns its value and the owner still reads it.
func TestOwnedSecretIsHiddenFromListSnapshotJournalAndStillRedacted(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	ctx := t.Context()
	user, _, err := f.store.PutSecret(ctx, ScopeGlobal, "", "USER_KEY", "", []byte("user-secret-value-1"))
	if err != nil {
		t.Fatal(err)
	}
	owned := putOwned(t, f, OwnerSSH, "ssh.cfg-1")
	putOwned(t, f, OwnerDatabase, "database.conn-1")

	list, err := f.store.ListSecrets(ctx, "", "")
	if err != nil || len(list) != 1 || list[0].SecretID != user.SecretID {
		t.Fatalf("ListSecrets = %+v, %v; want only the user secret", list, err)
	}
	if scoped, scopedErr := f.store.ListSecrets(ctx, ScopeGlobal, ""); scopedErr != nil || len(scoped) != 1 {
		t.Fatalf("scoped ListSecrets = %+v, %v", scoped, scopedErr)
	}
	snap, err := f.store.Snapshot(ctx)
	if err != nil || len(snap.Secrets) != 1 {
		t.Fatalf("Snapshot = %+v, %v", snap, err)
	}
	changes, err := f.store.ChangesSince(ctx, 0)
	if err != nil || len(changes) != 1 || changes[0].SecretID != user.SecretID {
		t.Fatalf("journal = %+v, %v; want only the user put", changes, err)
	}
	assertOwnedStillKnownAndReadable(t, f, owned.SecretID)
}

func assertOwnedStillKnownAndReadable(t *testing.T, f *secretFixture, ownedID string) {
	t.Helper()
	ctx := t.Context()
	known, err := f.store.KnownValues(ctx)
	if err != nil || len(known) != 3 {
		t.Fatalf("KnownValues = %d, %v; owned values must still be redacted", len(known), err)
	}
	got, err := f.store.OpenOwnedSecretValue(ctx, OwnerSSH, ownedID)
	if err != nil || !bytes.Equal(got, []byte(ownedCanary)) {
		t.Fatalf("owner read = %q, %v", got, err)
	}
	clear(got)
}

// FUG-298: the answer path resolves a secret by id through OpenSecretValue, so
// an owned record can never become an agent's answer.
func TestPublicPathsCannotReadReplaceOrDeleteAnOwnedRecord(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	ctx := t.Context()
	owned := putOwned(t, f, OwnerSSH, "ssh.cfg-1")

	if v, err := f.store.OpenSecretValue(ctx, owned.SecretID); errcode.CodeOf(err) != errcode.StoreRecordNotFound || len(v) != 0 {
		t.Fatalf("public open = %q, %v; want not found", v, err)
	}
	if _, _, err := f.store.DeleteSecret(ctx, owned.SecretID); errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		t.Fatalf("public delete code = %v; want not found", errcode.CodeOf(err))
	}
	// Defense in depth: even past the name check, the row's owner decides.
	_, _, err := f.store.put(ctx, OwnerNone, ScopeGlobal, "", "ssh.cfg-1", "", []byte("attacker-value"))
	if errcode.CodeOf(err) != errcode.SecretsInvalidName {
		t.Fatalf("ownerless replace code = %v; want reserved", errcode.CodeOf(err))
	}
	got, err := f.store.OpenOwnedSecretValue(ctx, OwnerSSH, owned.SecretID)
	if err != nil || string(got) != ownedCanary {
		t.Fatalf("owned value changed: %q, %v", got, err)
	}
}

// FUG-298: a user or agent cannot create an internal-looking record.
func TestPublicPutRefusesNamesReservedForHostServices(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	for _, name := range []string{"ssh.x", "SSH.x", "ssh.", "database.prod", "Database.a"} {
		if _, _, err := f.store.PutSecret(t.Context(), ScopeGlobal, "", name, "", []byte("12345678")); errcode.CodeOf(err) != errcode.SecretsInvalidName {
			t.Fatalf("PutSecret(%q) code = %v; want secrets_invalid_name", name, errcode.CodeOf(err))
		}
	}
	for _, name := range []string{"ssh", "sshkey", "ssh-key", "database_url"} {
		if _, _, err := f.store.PutSecret(t.Context(), ScopeGlobal, "", name, "", []byte("12345678")); err != nil {
			t.Fatalf("PutSecret(%q): %v", name, err)
		}
	}
}

func TestOnlyTheOwnerReadsReplacesOrDeletes(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	ctx := t.Context()
	owned := putOwned(t, f, OwnerSSH, "ssh.cfg-1")

	if _, err := f.store.OpenOwnedSecretValue(ctx, OwnerDatabase, owned.SecretID); errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		t.Fatalf("other owner open code = %v", errcode.CodeOf(err))
	}
	if err := f.store.DeleteOwnedSecret(ctx, OwnerDatabase, owned.SecretID); errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		t.Fatalf("other owner delete code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.PutOwnedSecret(ctx, OwnerDatabase, ScopeGlobal, "", "ssh.cfg-1", "", []byte("12345678")); errcode.CodeOf(err) != errcode.SecretsInvalidName {
		t.Fatalf("other owner replace code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.PutOwnedSecret(ctx, OwnerSSH, ScopeGlobal, "", "plain-name", "", []byte("12345678")); errcode.CodeOf(err) != errcode.SecretsInvalidName {
		t.Fatalf("owned put outside the reserved space code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.PutOwnedSecret(ctx, OwnerNone, ScopeGlobal, "", "ssh.x", "", []byte("12345678")); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("unknown owner put code = %v", errcode.CodeOf(err))
	}
	if _, err := f.store.OpenOwnedSecretValue(ctx, OwnerNone, owned.SecretID); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("unknown owner open code = %v", errcode.CodeOf(err))
	}
	if err := f.store.DeleteOwnedSecret(ctx, OwnerNone, owned.SecretID); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("unknown owner delete code = %v", errcode.CodeOf(err))
	}

	replaced, err := f.store.PutOwnedSecret(ctx, OwnerSSH, ScopeGlobal, "", "ssh.cfg-1", "", []byte("replacement-value"))
	if err != nil || replaced.SecretID != owned.SecretID {
		t.Fatalf("owner replace = %+v, %v", replaced, err)
	}
	if err := f.store.DeleteOwnedSecret(ctx, OwnerSSH, owned.SecretID); err != nil {
		t.Fatalf("owner delete: %v", err)
	}
	if _, err := f.store.OpenOwnedSecretValue(ctx, OwnerSSH, owned.SecretID); errcode.CodeOf(err) != errcode.StoreRecordNotFound {
		t.Fatalf("open after delete code = %v", errcode.CodeOf(err))
	}
}

// An owned record does not eat the user's per-scope quota.
func TestOwnedRecordsDoNotCountTowardTheUserQuota(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	putOwned(t, f, OwnerSSH, "ssh.cfg-1")
	if _, err := f.store.db.ExecContext(t.Context(),
		`INSERT INTO secret_records (secret_id, scope_kind, scope_id, name, key_id, sealed_value, created_at, updated_at)
		 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)
		 SELECT 'id' || i, 'global', '', 'N' || i, 'v1', x'00', 0, 0 FROM n`, MaxSecretsPerScope-1); err != nil {
		t.Fatal(err)
	}
	if _, _, err := f.store.PutSecret(t.Context(), ScopeGlobal, "", "LAST", "", []byte("12345678")); err != nil {
		t.Fatalf("user put below the quota: %v", err)
	}
}

// FUG-298: only records an SSH configuration of the same scope references
// become owned, each gets a tombstone event, and user rows stay untouched.
func TestMigrationBackfillsOnlyReferencedSSHRecords(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	db := openLegacyDB(t)
	seed, readErr := os.ReadFile(filepath.Join("testdata", "legacy_ssh_seed.sql"))
	if readErr != nil {
		t.Fatal(readErr)
	}
	mustExec(t, db, string(seed))
	all, migErr := storage.Migrations()
	if migErr != nil {
		t.Fatal(migErr)
	}
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	if err := storage.RunMigrations(ctx, db, clk, all); err != nil {
		t.Fatal(err)
	}
	for id, want := range map[string]string{"a": "sshconn", "b": "", "c": "", "d": "", "e": ""} {
		var owner string
		if err := db.QueryRowContext(ctx, `SELECT owner FROM secret_records WHERE secret_id = ?`, id).Scan(&owner); err != nil || owner != want {
			t.Fatalf("owner of %s = %q, %v; want %q", id, owner, err, want)
		}
	}
	assertEventCounts(t, db)
}

func assertEventCounts(t *testing.T, db *sql.DB) {
	t.Helper()
	count := func(query string) int {
		var n int
		if err := db.QueryRowContext(t.Context(), query).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	if puts := count(`SELECT COUNT(*) FROM secret_events WHERE kind = 'secret_put'`); puts != 5 {
		t.Fatalf("put events = %d; want all 5 kept", puts)
	}
	if n := count(`SELECT COUNT(*) FROM secret_events WHERE kind = 'secret_deleted' AND secret_id = 'a'`); n != 1 {
		t.Fatalf("tombstones for the owned record = %d; want 1", n)
	}
	if n := count(`SELECT COUNT(*) FROM secret_events WHERE kind = 'secret_deleted'`); n != 1 {
		t.Fatalf("tombstones = %d; want only the owned one", n)
	}
}

func TestListOwnedSecretsReturnsOnlyThatOwnersRowsInOrder(t *testing.T) {
	t.Parallel()
	f := newSecretFixture(t)
	putOwned(t, f, OwnerSSH, "ssh.b")
	putOwned(t, f, OwnerSSH, "ssh.a")
	putOwned(t, f, OwnerDatabase, "database.x")
	if _, _, err := f.store.PutSecret(t.Context(), ScopeGlobal, "", "USER", "", []byte("12345678")); err != nil {
		t.Fatal(err)
	}
	got, err := f.store.ListOwnedSecrets(t.Context(), OwnerSSH)
	if err != nil || len(got) != 2 || got[0].Name != "ssh.a" || got[1].Name != "ssh.b" {
		t.Fatalf("ListOwnedSecrets = %+v, %v", got, err)
	}
	if _, err := f.store.ListOwnedSecrets(t.Context(), OwnerNone); errcode.CodeOf(err) != errcode.InvalidArgument {
		t.Fatalf("unknown owner code = %v", errcode.CodeOf(err))
	}
}

func TestValidateOwnedNameRejectsAnInvalidName(t *testing.T) {
	t.Parallel()
	if err := ValidateOwnedName(OwnerSSH, "ssh.bad name"); errcode.CodeOf(err) != errcode.SecretsInvalidName {
		t.Fatalf("code = %v", errcode.CodeOf(err))
	}
}

// openLegacyDB returns a database migrated up to the release before the owner
// column, which is migration 34.
func openLegacyDB(t *testing.T) *sql.DB {
	t.Helper()
	const ownerVersion = 34
	db, err := storage.Open(t.Context(), filepath.Join(t.TempDir(), "legacy.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	})
	all, err := storage.Migrations()
	if err != nil {
		t.Fatal(err)
	}
	if all[ownerVersion-1].Version != ownerVersion {
		t.Fatalf("migration %d is %d", ownerVersion, all[ownerVersion-1].Version)
	}
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	if err := storage.RunMigrations(t.Context(), db, clk, all[:ownerVersion-1]); err != nil {
		t.Fatal(err)
	}
	return db
}

func mustExec(t *testing.T, db *sql.DB, query string, args ...any) {
	t.Helper()
	if _, err := db.ExecContext(t.Context(), query, args...); err != nil {
		t.Fatal(err)
	}
}
