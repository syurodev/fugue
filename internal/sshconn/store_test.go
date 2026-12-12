package sshconn

import (
	"bytes"
	"reflect"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const globalName = "global one"

func TestSSHE01RoundTripSurvivesRestart(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.save(newKey("bastion"))
	if saved.ID == "" || saved.Port != 2222 || saved.CreatedAt.IsZero() {
		t.Fatalf("saved = %+v", saved)
	}
	// A new Service over the same database and vault is a host restart.
	restarted := f.build()
	got, err := restarted.Get(t.Context(), saved.ID, "")
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(got, saved) {
		t.Fatalf("after restart = %+v, want %+v", got, saved)
	}
	listing, err := restarted.List(t.Context(), "")
	if err != nil || len(listing.Configs) != 1 || listing.DetailsWithheld {
		t.Fatalf("List = %+v, %v", listing, err)
	}
}

func TestSSHE01DefaultPortAndKeyPathAsTyped(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c := keyConfig("a")
	c.Port = 0
	c.KeyPath = "~/keys/../keys/id"
	got := f.save(&c)
	if got.Port != DefaultPort || got.KeyPath != "~/keys/../keys/id" {
		t.Fatalf("port/key path = %d %q, want 22 and the path as typed", got.Port, got.KeyPath)
	}
	agent := keyConfig("b")
	agent.Auth, agent.KeyPath = AuthAgent, "/stale/path"
	if got := f.save(&agent); got.KeyPath != "" {
		t.Fatalf("agent config kept a key path %q", got.KeyPath)
	}
}

func TestSSHE01StoredRowHoldsNoPlaintext(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.save(newKey("bastion"))
	var sealed []byte
	if err := f.db.QueryRowContext(t.Context(), `SELECT sealed_body FROM ssh_configs`).Scan(&sealed); err != nil {
		t.Fatal(err)
	}
	for _, leak := range []string{testHost, testSSHUser, "id_ed25519"} {
		if bytes.Contains(sealed, []byte(leak)) {
			t.Fatalf("sealed body contains %q in plaintext", leak)
		}
	}
}

func TestSSHE01ScopeIsolation(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	glob := f.save(newKey(globalName))
	wsA := f.save(newWS("in a", "ws-a"))
	f.save(newWS("in b", "ws-b"))

	for _, tc := range []struct {
		workspace string
		want      []string
	}{
		{"", []string{globalName}},
		{"ws-a", []string{globalName, "in a"}},
		{"ws-b", []string{globalName, "in b"}},
		{"ws-other", []string{globalName}},
	} {
		l, err := f.svc.List(t.Context(), tc.workspace)
		if err != nil || !reflect.DeepEqual(names(l), tc.want) {
			t.Fatalf("List(%q) = %v, %v; want %v", tc.workspace, names(l), err, tc.want)
		}
	}
	if _, err := f.svc.Get(t.Context(), glob.ID, "ws-b"); err != nil {
		t.Fatalf("global config must be visible everywhere: %v", err)
	}
	ctx := t.Context()
	_, err := f.svc.Get(ctx, wsA.ID, "ws-b")
	wantCode(t, err, errcode.SSHNotFound)
	_, err = f.svc.Get(ctx, wsA.ID, "")
	wantCode(t, err, errcode.SSHNotFound)
	_, err = f.svc.Delete(ctx, wsA.ID, "ws-b", true)
	wantCode(t, err, errcode.SSHNotFound)
	_, err = f.svc.Duplicate(ctx, wsA.ID, "ws-b", "")
	wantCode(t, err, errcode.SSHNotFound)
	update := wsA
	update.Scope.WorkspaceID = "ws-b"
	_, err = f.svc.Save(ctx, &SaveInput{Config: update})
	wantCode(t, err, errcode.SSHNotFound)
	// The scope of an existing configuration cannot move.
	moved := glob
	moved.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: "ws-a"}
	_, err = f.svc.Save(ctx, &SaveInput{Config: moved})
	wantCode(t, err, errcode.SSHInvalidConfig)
}

func TestSSHNameIsUniqueWithinScope(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	first := f.save(newKey("same"))
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: keyConfig("same")})
	wantCode(t, err, errcode.SSHNameTaken)
	// The same name in another scope is fine.
	f.save(newWS("same", "ws-a"))
	f.save(newWS("same", "ws-b"))
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: wsConfig("same", "ws-a")})
	wantCode(t, err, errcode.SSHNameTaken)
	// Renaming onto a taken name is refused; saving a config under its own name is not.
	other := f.save(newKey("other"))
	other.Name = "same"
	_, err = f.svc.Save(t.Context(), &SaveInput{Config: other})
	wantCode(t, err, errcode.SSHNameTaken)
	first.Host = "elsewhere.example.internal"
	if got := f.save(&first); got.Host != "elsewhere.example.internal" || got.CreatedAt != first.CreatedAt {
		t.Fatalf("update = %+v", got)
	}
}

func TestSSHE03DeleteInUseReturnsUsersAndNeedsConfirm(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.opts.Usage = fakeUsage{users: map[string][]User{}}
	jump := f.save(newKey("jump"))
	inner := keyConfig("inner")
	inner.ProxyJumpID = jump.ID
	innerSaved := f.save(&inner)
	f.opts.Usage = fakeUsage{users: map[string][]User{jump.ID: {{Kind: "database_connection", ID: "db-1", Name: "prod-db"}}}}
	f.svc = f.build()

	res, err := f.svc.Delete(t.Context(), jump.ID, "", false)
	if err != nil || res.Deleted || len(res.Users) != 2 {
		t.Fatalf("unconfirmed delete = %+v, %v; want kept with 2 users", res, err)
	}
	if res.Users[0].Kind != UserKindSSHConfig || res.Users[0].ID != innerSaved.ID || res.Users[1].Name != "prod-db" {
		t.Fatalf("users = %+v", res.Users)
	}
	if _, getErr := f.svc.Get(t.Context(), jump.ID, ""); getErr != nil {
		t.Fatalf("configuration vanished without confirm: %v", getErr)
	}
	res, err = f.svc.Delete(t.Context(), jump.ID, "", true)
	if err != nil || !res.Deleted {
		t.Fatalf("confirmed delete = %+v, %v", res, err)
	}
	_, getErr := f.svc.Get(t.Context(), jump.ID, "")
	wantCode(t, getErr, errcode.SSHNotFound)
	// The configuration that used it keeps working without a dangling jump.
	if got, getErr := f.svc.Get(t.Context(), innerSaved.ID, ""); getErr != nil || got.ProxyJumpID != "" {
		t.Fatalf("referrer = %+v, %v; want jump cleared", got, getErr)
	}
}

func TestSSHE03DeleteUnusedNeedsNoConfirmAndRemovesSecret(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	c, err := f.saveSecret(newKey("a"), testPassphrase)
	if err != nil || f.secrets.count() != 1 {
		t.Fatalf("save = %+v, %v; stored %d", c, err, f.secrets.count())
	}
	res, err := f.svc.Delete(t.Context(), c.ID, "", false)
	if err != nil || !res.Deleted || len(res.Users) != 0 {
		t.Fatalf("Delete = %+v, %v", res, err)
	}
	if f.secrets.count() != 0 {
		t.Fatal("the stored secret outlived its configuration")
	}
}

func TestSSHLockedVaultListsOnlyIDNameScope(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	saved := f.save(newKey("bastion"))
	f.vault.Lock()

	l, err := f.svc.List(t.Context(), "")
	if err != nil || !l.DetailsWithheld || len(l.Configs) != 1 {
		t.Fatalf("locked List = %+v, %v", l, err)
	}
	want := Config{ID: saved.ID, Name: "bastion", Scope: Scope{Kind: ScopeGlobal}}
	if !reflect.DeepEqual(l.Configs[0], want) {
		t.Fatalf("locked entry = %+v, want only id, name and scope: %+v", l.Configs[0], want)
	}
	ctx := t.Context()
	_, err = f.svc.Get(ctx, saved.ID, "")
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.Save(ctx, &SaveInput{Config: keyConfig("x")})
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.Delete(ctx, saved.ID, "", true)
	wantCode(t, err, errcode.FailedPrecondition)
	_, err = f.svc.Duplicate(ctx, saved.ID, "", "")
	wantCode(t, err, errcode.FailedPrecondition)
}

func TestSSHDuplicateNeverCopiesSecretOrTrust(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	src, err := f.saveSecret(newKey("bastion"), testPassphrase)
	if err != nil || !src.HasSecret {
		t.Fatalf("source = %+v, %v", src, err)
	}
	before := f.secrets.count()
	dup, err := f.svc.Duplicate(t.Context(), src.ID, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if dup.HasSecret || dup.ID == src.ID || dup.Name != "bastion (copy)" || len(dup.TrustedHostKeys) != 0 {
		t.Fatalf("duplicate = %+v", dup)
	}
	if f.secrets.count() != before {
		t.Fatal("Duplicate wrote to the secret store")
	}
	got, err := f.svc.Get(t.Context(), dup.ID, "")
	if err != nil || got.HasSecret {
		t.Fatalf("stored duplicate = %+v, %v; has_secret must be false", got, err)
	}
}

func TestSSHDuplicateNamesAreUnique(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	src := f.save(newKey("bastion"))
	for _, want := range []string{"bastion (copy)", "bastion (copy 2)"} {
		dup, err := f.svc.Duplicate(t.Context(), src.ID, "", "")
		if err != nil || dup.Name != want {
			t.Fatalf("duplicate = %+v, %v; want %q", dup, err, want)
		}
	}
	_, err := f.svc.Duplicate(t.Context(), src.ID, "", "bastion")
	wantCode(t, err, errcode.SSHNameTaken)
}

func TestSSHDuplicateNameFitsTheLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	long := f.save(newKey(strings.Repeat("n", MaxNameRunes)))
	if d, err := f.svc.Duplicate(t.Context(), long.ID, "", ""); err != nil || len([]rune(d.Name)) > MaxNameRunes {
		t.Fatalf("copy of a 100-rune name = %q, %v", d.Name, err)
	}
}

func TestSSHScopeCountLimit(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	for i := range MaxConfigs {
		c := keyConfig("n" + strings.Repeat("x", i%7) + string(rune('A'+i%26)) + strings.Repeat("y", i/26))
		if _, err := f.svc.Save(t.Context(), &SaveInput{Config: c}); err != nil {
			t.Fatalf("save %d: %v", i, err)
		}
	}
	_, err := f.svc.Save(t.Context(), &SaveInput{Config: keyConfig("one too many")})
	wantCode(t, err, errcode.SSHInvalidConfig)
}

func TestSSHDuplicateDropsTrustedHostKeys(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	src := f.save(newKey("bastion"))
	// S1b writes trusted keys; seed one the way it will, through the store.
	r, err := loadRow(t.Context(), f.db, src.ID)
	if err != nil {
		t.Fatal(err)
	}
	_, b, err := f.svc.open(&r)
	if err != nil {
		t.Fatal(err)
	}
	b.TrustedHostKeys = []string{"SHA256:abc"}
	if updErr := f.svc.update(t.Context(), f.db, &src, &b); updErr != nil {
		t.Fatal(updErr)
	}
	if got, getErr := f.svc.Get(t.Context(), src.ID, ""); getErr != nil || len(got.TrustedHostKeys) != 1 {
		t.Fatalf("seed failed: %+v, %v", got, getErr)
	}
	dup, err := f.svc.Duplicate(t.Context(), src.ID, "", "")
	if err != nil || len(dup.TrustedHostKeys) != 0 {
		t.Fatalf("duplicate = %+v, %v; trust must not follow a copy", dup, err)
	}
	if got, getErr := f.svc.Get(t.Context(), dup.ID, ""); getErr != nil || len(got.TrustedHostKeys) != 0 {
		t.Fatalf("stored duplicate kept trusted keys: %+v, %v", got, getErr)
	}
}
