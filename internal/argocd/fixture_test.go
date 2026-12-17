package argocd

import (
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	testPassword   = "hunter2-correct-horse-9"
	testUser       = "admin"
	probeVersion   = "v3.0.11+abc"
	labelProd      = "prod"
	labelStg       = "stg"
	groupOps       = "ops"
	testArgoOrigin = "https://argo.example.com"
)

// fakeSecrets is an in-memory SecretPort.
type fakeSecrets struct {
	mu      sync.Mutex
	byID    map[string][]byte
	byName  map[string]string
	counter int
	// afterPut, when set, runs after every PutSecret, outside the lock.
	afterPut func()
}

func newFakeSecrets() *fakeSecrets {
	return &fakeSecrets{byID: map[string][]byte{}, byName: map[string]string{}}
}

func (f *fakeSecrets) PutSecret(_ context.Context, scope Scope, name string, value []byte) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	key := string(scope.Kind) + ":" + scope.WorkspaceID + ":" + name
	id, ok := f.byName[key]
	if !ok {
		f.counter++
		id = "secret-" + strconv.Itoa(f.counter)
		f.byName[key] = id
	}
	f.byID[id] = append([]byte(nil), value...)
	hook := f.afterPut
	f.mu.Unlock()
	if hook != nil {
		hook()
	}
	f.mu.Lock()
	return id, nil
}

func (f *fakeSecrets) ReadSecret(_ context.Context, id string) ([]byte, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	v, ok := f.byID[id]
	if !ok {
		return nil, errcode.New(errcode.StoreRecordNotFound, "secret not found")
	}
	return append([]byte(nil), v...), nil
}

func (f *fakeSecrets) DeleteSecret(_ context.Context, id string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	delete(f.byID, id)
	return nil
}

func (f *fakeSecrets) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.byID)
}

// fakeArgo is a fake ArgoCD server. Its fields are set before a request that
// reads them; counters are atomic.
type fakeArgo struct {
	*httptest.Server
	mu sync.Mutex
	// settings is the JSON the settings endpoint returns.
	settings string
	// issued is the token the next login returns; a login with another password
	// than password gets 401.
	password string
	tokenSeq int
	// valid holds the tokens the applications endpoint accepts.
	valid map[string]bool
	// loginStatus overrides the login answer when non-zero.
	loginStatus int
	// passwords are the passwords every login attempt carried.
	passwords []string
	// redirectTo makes the applications endpoint redirect there.
	redirectTo string
	// appsStatus makes the applications endpoint answer that status.
	appsStatus int

	// loginGate, when set, holds every login until it is closed or the client
	// gives up; loginSeen gets one value when a login arrives.
	loginGate chan struct{}
	loginSeen chan struct{}

	logins, apps, settingsCalls, versionCalls atomic.Int32
	lastAuth                                  atomic.Value
}

func newFakeArgo(t *testing.T) *fakeArgo {
	t.Helper()
	f := &fakeArgo{password: testPassword, valid: map[string]bool{}, settings: `{"userLoginsDisabled":false}`}
	f.Server = httptest.NewServer(http.HandlerFunc(f.serve))
	t.Cleanup(f.Close)
	return f
}

func (f *fakeArgo) serve(w http.ResponseWriter, r *http.Request) {
	if r.URL.Path == "/api/v1/session" && f.holdLogin(r) {
		return
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	switch r.URL.Path {
	case "/api/v1/settings":
		f.settingsCalls.Add(1)
		reply(w, f.settings)
	case "/api/version":
		f.versionCalls.Add(1)
		reply(w, `{"Version":"`+probeVersion+`"}`)
	case "/api/v1/session":
		f.login(w, r)
	case "/api/v1/session/userinfo":
		reply(w, fmt.Sprintf(`{"loggedIn":%t}`, f.authorized(r)))
	case "/api/v1/applications":
		f.applications(w, r)
	default:
		w.WriteHeader(http.StatusNotFound)
	}
}

// holdLogin blocks a login while the gate is set; it reports true when the
// client left first.
func (f *fakeArgo) holdLogin(r *http.Request) bool {
	f.mu.Lock()
	gate, seen := f.loginGate, f.loginSeen
	f.mu.Unlock()
	if gate == nil {
		return false
	}
	seen <- struct{}{}
	select {
	case <-gate:
		return false
	case <-r.Context().Done():
		return true
	}
}

// reply writes a canned body; a failed write is a broken connection the client
// reports on its own side.
func reply(w http.ResponseWriter, body string) {
	if _, err := io.WriteString(w, body); err != nil {
		w.WriteHeader(http.StatusInternalServerError)
	}
}

func (f *fakeArgo) login(w http.ResponseWriter, r *http.Request) {
	f.logins.Add(1)
	var in struct{ Username, Password string }
	body, readErr := io.ReadAll(r.Body)
	if json.Unmarshal(body, &in) == nil {
		f.passwords = append(f.passwords, in.Password)
	}
	if readErr != nil || json.Unmarshal(body, &in) != nil || in.Password != f.password || f.loginStatus != 0 {
		status := http.StatusUnauthorized
		if f.loginStatus != 0 {
			status = f.loginStatus
		}
		w.WriteHeader(status)
		reply(w, `{"error":"Invalid username or password"}`)
		return
	}
	tok := f.newToken()
	f.valid[tok] = true
	reply(w, `{"token":"`+tok+`"}`)
}

func (f *fakeArgo) applications(w http.ResponseWriter, r *http.Request) {
	f.apps.Add(1)
	f.lastAuth.Store(r.Header.Get("Authorization"))
	switch {
	case f.redirectTo != "":
		w.Header().Set("Location", f.redirectTo)
		w.WriteHeader(http.StatusFound)
	case f.appsStatus != 0:
		w.WriteHeader(f.appsStatus)
	case !f.authorized(r):
		w.WriteHeader(http.StatusUnauthorized)
	default:
		reply(w, `{"items":[]}`)
	}
}

func (f *fakeArgo) authorized(r *http.Request) bool {
	const prefix = "Bearer "
	h := r.Header.Get("Authorization")
	return len(h) > len(prefix) && f.valid[h[len(prefix):]]
}

// newToken makes a JWT-shaped token that expires an hour after the epoch plus
// the sequence number, so each call differs.
func (f *fakeArgo) newToken() string {
	f.tokenSeq++
	enc := base64.RawURLEncoding.EncodeToString
	claims := `{"exp":` + strconv.Itoa(4102444800+f.tokenSeq) + `,"iss":"argocd"}`
	return enc([]byte(`{"alg":"HS256"}`)) + "." + enc([]byte(claims)) + "." + enc([]byte("signature-"+strconv.Itoa(f.tokenSeq)))
}

func (f *fakeArgo) revokeAll() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.valid = map[string]bool{}
}

func (f *fakeArgo) setPassword(p string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.password = p
}

type fixture struct {
	t       *testing.T
	db      *sql.DB
	vault   *vault.Service
	secrets *fakeSecrets
	clk     *clock.Fake
	logs    *testutil.SyncBuffer
	svc     *Service
	argo    *fakeArgo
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
		t: t, db: db, vault: cheapvault.Unlocked(t), secrets: newFakeSecrets(), logs: &testutil.SyncBuffer{},
		clk: clock.NewFake(time.Date(2026, 12, 16, 9, 0, 0, 0, time.UTC)), argo: newFakeArgo(t),
	}
	f.svc = f.build()
	return f
}

// build makes a Service over the fixture's database and vault, as a host
// restart does.
func (f *fixture) build() *Service {
	f.t.Helper()
	svc, err := New(&Options{
		DB: f.db, Vault: f.vault, Secrets: f.secrets, Clock: f.clk, IDs: ids.NewSequence("prof-"),
		Logger: slogTo(f.logs),
	})
	if err != nil {
		f.t.Fatal(err)
	}
	f.t.Cleanup(svc.Close)
	return svc
}

// local is a valid local profile on the fake server.
func (f *fixture) local(name string) Profile {
	return Profile{
		Name: name, BaseURL: f.argo.URL, AuthMode: AuthLocal, EnvLabel: "dev", Username: testUser,
		SaveMode: SaveForever, Scope: Scope{Kind: ScopeGlobal},
	}
}

func (f *fixture) save(p *Profile, secret string) Profile {
	f.t.Helper()
	out, err := f.svc.Save(f.t.Context(), &SaveInput{Profile: *p, Secret: redact.NewSecret(secret)})
	if err != nil {
		f.t.Fatalf("Save(%q): %v", p.Name, err)
	}
	return out
}

func (f *fixture) connect(id string) AuthStatus {
	f.t.Helper()
	st, err := f.svc.Connect(f.t.Context(), id, "")
	if err != nil {
		f.t.Fatalf("Connect: %v", err)
	}
	return st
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

// slogTo returns a debug-level logger into buf, so a leak at any level shows.
func slogTo(buf *testutil.SyncBuffer) *slog.Logger {
	return slog.New(redact.NewTextHandler(buf, slog.LevelDebug))
}

func redactSecret(v string) redact.Secret { return redact.NewSecret(v) }

// status reads the session state of a profile in the global scope.
func (f *fixture) status(id string) AuthStatus {
	f.t.Helper()
	st, err := f.svc.GetAuthStatus(f.t.Context(), id, "")
	if err != nil {
		f.t.Fatalf("GetAuthStatus: %v", err)
	}
	return st
}
