package sshconn

import (
	"context"
	"database/sql"
	"path/filepath"
	"sort"
	"strconv"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	testPassphrase = "correct-horse-battery-staple-9"
	testHost       = "bastion.example.internal"
	testSSHUser    = "deploy"
)

// fakeSecrets is an in-memory SecretPort.
type fakeSecrets struct {
	mu      sync.Mutex
	byName  map[string][]byte
	idOf    map[string]string
	nameOf  map[string]string
	putErr  error
	delErr  error
	counter int
	// db, when set, makes every call open a transaction on the host database
	// the way the real secret store does; it deadlocks if Save still holds one.
	db *sql.DB
}

func newFakeSecrets() *fakeSecrets {
	return &fakeSecrets{byName: map[string][]byte{}, idOf: map[string]string{}, nameOf: map[string]string{}}
}

func (f *fakeSecrets) PutSecret(ctx context.Context, scope Scope, name string, value []byte) (string, error) {
	f.touchDB(ctx)
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.putErr != nil {
		return "", f.putErr
	}
	key := string(scope.Kind) + ":" + scope.WorkspaceID + ":" + name
	id, ok := f.idOf[key]
	if !ok {
		f.counter++
		id = "secret-" + strconv.Itoa(f.counter)
		f.idOf[key], f.nameOf[id] = id, key
	}
	f.byName[id] = append([]byte(nil), value...)
	return id, nil
}

func (f *fakeSecrets) touchDB(ctx context.Context) {
	if f.db == nil {
		return
	}
	tx, err := f.db.BeginTx(ctx, nil)
	if err == nil {
		err = tx.Rollback()
	}
	if err != nil {
		panic("fake secret store could not use the database: " + err.Error())
	}
}

func (f *fakeSecrets) DeleteSecret(_ context.Context, id string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.delErr != nil {
		return f.delErr
	}
	delete(f.byName, id)
	return nil
}

func (f *fakeSecrets) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.byName)
}

type fakeUsage struct{ users map[string][]User }

func (f fakeUsage) ConfigUsers(_ context.Context, id string) ([]User, error) { return f.users[id], nil }

type fixture struct {
	t       *testing.T
	db      *sql.DB
	vault   *vault.Service
	secrets *fakeSecrets
	clk     *clock.Fake
	svc     *Service
	opts    Options
}

func newFixture(t *testing.T) *fixture {
	t.Helper()
	db, err := storage.Open(t.Context(), migrateddb.Write(t, filepath.Join(t.TempDir(), "test.db")))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := db.Close(); closeErr != nil {
			t.Error(closeErr)
		}
	})
	f := &fixture{t: t, db: db, vault: cheapvault.Unlocked(t), secrets: newFakeSecrets(), clk: clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))}
	f.secrets.db = db
	f.opts = Options{DB: db, Vault: f.vault, Secrets: f.secrets, Clock: f.clk, IDs: ids.NewSequence("cfg-"), Home: t.TempDir(), LocalUser: "alice"}
	f.svc = f.build()
	return f
}

// build makes a Service over the fixture's database and vault, as a host
// restart does.
func (f *fixture) build() *Service {
	f.t.Helper()
	opts := f.opts
	svc, err := New(&opts)
	if err != nil {
		f.t.Fatal(err)
	}
	f.t.Cleanup(svc.Close)
	return svc
}

func keyConfig(name string) Config {
	return Config{
		Name: name, Host: testHost, Port: 2222, User: testSSHUser, Auth: AuthKeyFile,
		KeyPath: "~/.ssh/id_ed25519", SaveMode: SaveForever, Scope: Scope{Kind: ScopeGlobal},
	}
}

func wsConfig(name, ws string) Config {
	c := keyConfig(name)
	c.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: ws}
	return c
}

func newKey(name string) *Config {
	c := keyConfig(name)
	return &c
}

func newWS(name, ws string) *Config {
	c := wsConfig(name, ws)
	return &c
}

func (f *fixture) save(c *Config) Config {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Config: *c})
	if err != nil {
		f.t.Fatalf("Save(%q): %v", c.Name, err)
	}
	return out
}

func (f *fixture) saveSecret(c *Config, secret string) (Config, error) {
	return f.svc.Save(f.t.Context(), &SaveInput{Config: *c, Secret: redact.NewSecret(secret)})
}

func wantCode(t *testing.T, err error, want errcode.Code) {
	t.Helper()
	if err == nil {
		t.Fatalf("error = nil, want code %q", want)
	}
	if got := errcode.CodeOf(err); got != want {
		t.Fatalf("code = %q, want %q (%v)", got, want, err)
	}
}

func names(l Listing) []string {
	out := make([]string, 0, len(l.Configs))
	for i := range l.Configs {
		out = append(out, l.Configs[i].Name)
	}
	sort.Strings(out)
	return out
}

// saveWithSecret saves c with the test passphrase and fails the test on error.
func (f *fixture) saveWithSecret(c *Config) Config {
	f.t.Helper()
	out, err := f.saveSecret(c, testPassphrase)
	if err != nil {
		f.t.Fatalf("Save(%q) with a secret: %v", c.Name, err)
	}
	return out
}
