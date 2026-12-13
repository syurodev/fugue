package database

import (
	"context"
	"database/sql"
	"fmt"
	"net"
	"path/filepath"
	"strconv"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	testSSHGlobal    = "ssh-global"
	testSSHWorkspace = "ssh-ws"
	testWS           = "ws-1"
	testDB           = "app"
	labelDev         = "dev"
	labelProd        = "prod"
	testOtherHost    = "other.example.internal"
	testCAPath       = "/etc/ca.pem"
	testCertPath     = "/etc/c.pem"
	testKeyPath      = "/etc/k.pem"
	testNope         = "nope"
	testRoot         = "root"
	testLocalhost    = "localhost"
	testLoopbackIP   = "127.0.0.1"
	stubCachingSha2  = "caching_sha2_password"
	testEvilHost     = "evil.example.internal"
	testShortHost    = "h"
	testShop         = "shop"
	stubClearPlugin  = "mysql_clear_password"
	stubCleartext    = "cleartext"
	stubError        = "error"
	testPassword     = "correct-horse-battery-staple-9"
	testHost         = "db.example.internal"
	testUser         = "app_user"
)

// fakeSecrets is an in-memory SecretPort. Like the real secret store it opens a
// transaction on the host database on every call, so a Save or Delete that still
// holds one deadlocks the test.
type fakeSecrets struct {
	mu      sync.Mutex
	values  map[string][]byte
	ids     map[string]string
	counter int
	putErr  error
	onPut   func()
	db      *sql.DB
}

func newFakeSecrets() *fakeSecrets {
	return &fakeSecrets{values: map[string][]byte{}, ids: map[string]string{}}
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

func (f *fakeSecrets) PutSecret(ctx context.Context, scope Scope, name string, value []byte) (string, error) {
	f.touchDB(ctx)
	if f.onPut != nil {
		f.onPut()
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.putErr != nil {
		return "", f.putErr
	}
	key := string(scope.Kind) + ":" + scope.WorkspaceID + ":" + name
	id, ok := f.ids[key]
	if !ok {
		f.counter++
		id = "secret-" + strconv.Itoa(f.counter)
		f.ids[key] = id
	}
	f.values[id] = append([]byte(nil), value...)
	return id, nil
}

func (f *fakeSecrets) ReadSecret(ctx context.Context, id string) ([]byte, error) {
	f.touchDB(ctx)
	f.mu.Lock()
	defer f.mu.Unlock()
	v, ok := f.values[id]
	if !ok {
		return nil, errcode.New(errcode.StoreRecordNotFound, "secret not found")
	}
	return append([]byte(nil), v...), nil
}

func (f *fakeSecrets) DeleteSecret(_ context.Context, id string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	delete(f.values, id)
	return nil
}

func (f *fakeSecrets) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.values)
}

// fakeTunnels is a Tunnels with configurable scopes and Forward results.
type fakeTunnels struct {
	mu         sync.Mutex
	scopes     map[string]Scope
	errs       []error // Forward fails with these, in order, before it succeeds
	forwards   int
	released   int
	addr       string
	hosts      []string
	workspaces []string
	relCh      chan struct{}
}

func (f *fakeTunnels) ConfigScope(_ context.Context, id, workspaceID string) (Scope, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	sc, ok := f.scopes[id]
	if !ok || (sc.Kind == ScopeWorkspace && sc.WorkspaceID != workspaceID) {
		return Scope{}, errcode.New(errcode.SSHNotFound, "ssh configuration not found")
	}
	return sc, nil
}

func (f *fakeTunnels) Forward(_ context.Context, _, workspaceID, host string, _ int) (string, func(), error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.forwards++
	f.hosts = append(f.hosts, host)
	f.workspaces = append(f.workspaces, workspaceID)
	if len(f.errs) > 0 {
		err := f.errs[0]
		f.errs = f.errs[1:]
		return "", nil, err
	}
	addr := f.addr
	if addr == "" {
		addr = "127.0.0.1:" + strconv.Itoa(40000+f.forwards)
	}
	return addr, func() {
		f.mu.Lock()
		f.released++
		f.mu.Unlock()
		f.relCh <- struct{}{}
	}, nil
}

func (f *fakeTunnels) stats() (forwards, released int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.forwards, f.released
}

// fakeNet dials nothing: it hands out one end of a pipe, or fails.
type fakeNet struct {
	mu     sync.Mutex
	err    error
	dialed []string
}

func (n *fakeNet) DialContext(_ context.Context, _, addr string) (net.Conn, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.dialed = append(n.dialed, addr)
	if n.err != nil {
		return nil, n.err
	}
	a, b := net.Pipe()
	closeQuietly(b)
	return a, nil
}

// fakeDriver records the specs it was opened with and hands out fakeHandles.
type fakeDriver struct {
	mu      sync.Mutex
	specs   []*Spec
	handles []*fakeHandle
	openErr error
	pingErr error
	version string
	dbs     []string
	// openGate, when set, blocks Open until it is closed or the context ends.
	openGate chan struct{}
	opening  chan struct{}
	// conns are the connections handed to sessions; script, when set, prepares
	// each; connErr fails OpenConn.
	conns   []*fakeConn
	script  func(*fakeConn)
	connErr error
}

func (d *fakeDriver) conn(i int) *fakeConn {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.conns[i]
}

func (d *fakeDriver) Open(ctx context.Context, spec *Spec) (Handle, error) {
	d.mu.Lock()
	gate, opening := d.openGate, d.opening
	d.mu.Unlock()
	if opening != nil {
		select {
		case opening <- struct{}{}:
		case <-ctx.Done():
			return nil, fmt.Errorf("open: %w", ctx.Err())
		}
	}
	if gate != nil {
		select {
		case <-gate:
		case <-ctx.Done():
			return nil, fmt.Errorf("open: %w", ctx.Err())
		}
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.openErr != nil {
		return nil, d.openErr
	}
	h := &fakeHandle{d: d, closed: make(chan struct{})}
	d.specs = append(d.specs, spec)
	d.handles = append(d.handles, h)
	return h, nil
}

func (d *fakeDriver) opened() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return len(d.handles)
}

func (d *fakeDriver) handle(i int) *fakeHandle {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.handles[i]
}

type fakeHandle struct {
	d      *fakeDriver
	closed chan struct{}
	once   sync.Once
}

func (h *fakeHandle) OpenConn(context.Context) (Conn, error) {
	h.d.mu.Lock()
	defer h.d.mu.Unlock()
	if h.d.connErr != nil {
		return nil, h.d.connErr
	}
	c := newFakeConn()
	h.d.conns = append(h.d.conns, c)
	if h.d.script != nil {
		h.d.script(c)
	}
	return c, nil
}

func (h *fakeHandle) Ping(context.Context) (Info, error) {
	h.d.mu.Lock()
	defer h.d.mu.Unlock()
	if h.d.pingErr != nil {
		return Info{}, h.d.pingErr
	}
	return Info{Version: h.d.version}, nil
}

func (h *fakeHandle) ListDatabases(context.Context) ([]string, error) {
	h.d.mu.Lock()
	defer h.d.mu.Unlock()
	return h.d.dbs, nil
}

func (h *fakeHandle) Close() { h.once.Do(func() { close(h.closed) }) }

type fixture struct {
	t       *testing.T
	db      *sql.DB
	vault   *vault.Service
	secrets *fakeSecrets
	tunnels *fakeTunnels
	net     *fakeNet
	driver  *fakeDriver
	clk     *clock.Fake
	svc     *Service
	opts    Options
	home    string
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
	f := &fixture{
		t: t, db: db, vault: cheapvault.Unlocked(t), secrets: newFakeSecrets(), net: &fakeNet{},
		tunnels: &fakeTunnels{relCh: make(chan struct{}, 64), scopes: map[string]Scope{testSSHGlobal: {Kind: ScopeGlobal}, testSSHWorkspace: {Kind: ScopeWorkspace, WorkspaceID: testWS}}},
		driver:  &fakeDriver{version: "17.2", dbs: []string{testDB, "postgres"}},
		clk:     clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC)), home: t.TempDir(),
	}
	f.secrets.db = db
	f.opts = Options{
		DB: db, Vault: f.vault, Secrets: f.secrets, Tunnels: f.tunnels, Clock: f.clk, IDs: ids.NewSequence("conn-"),
		Home: f.home, Net: f.net,
		Drivers: map[Engine]Driver{EnginePostgres: f.driver, EngineMySQL: f.driver},
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	}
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

// pgConn is a valid new connection of a non-loopback host.
func pgConn(name string) Connection {
	return Connection{
		Name: name, Engine: EnginePostgres, Host: testHost, Port: 5432, Database: testDB, User: testUser,
		Auth: AuthUserPassword, SaveMode: SaveForever, EnvLabel: labelDev, WarnBeforeProdWrites: true,
		Scope: Scope{Kind: ScopeGlobal},
	}
}

func wsConn(name, ws string) Connection {
	c := pgConn(name)
	c.Scope = Scope{Kind: ScopeWorkspace, WorkspaceID: ws}
	return c
}

func (f *fixture) save(c *Connection) Connection {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Config: *c})
	if err != nil {
		f.t.Fatalf("Save(%q): %v", c.Name, err)
	}
	return out
}

func (f *fixture) saveWithPassword(c *Connection) Connection {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Config: *c, Secrets: Secrets{Password: redact.NewSecret(testPassword)}})
	if err != nil {
		f.t.Fatalf("Save(%q) with a password: %v", c.Name, err)
	}
	return out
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

// awaitClosed waits until a fake handle was closed.
func awaitClosed(t *testing.T, h *fakeHandle) {
	t.Helper()
	testutil.Await(t, h.closed)
}

// memoryPassword is the UNTIL_RESTART password held in RAM for a connection.
func (f *fixture) memoryPassword(id string) (string, bool) {
	f.svc.memMu.Lock()
	defer f.svc.memMu.Unlock()
	v, ok := f.svc.memory[memKey{id, kindPassword}]
	return string(v), ok
}
