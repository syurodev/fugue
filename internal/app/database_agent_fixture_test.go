package app

import (
	"context"
	"encoding/json"
	"hash/fnv"
	"log/slog"
	"net"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	dbSessA     = "session-db-a"
	dbSessB     = "session-db-b"
	dbSessOther = "session-db-other"
	dbSessPlan  = "session-db-plan"
	dbSessNoWS  = "session-db-nows"
	dbWSOther   = "ws-2"
	liveDBName  = "fugue_test"
	liveDBUser  = "fugue"
	liveDBPhr   = "fugue-ci-only-password"

	dbLabelDev   = "dev"
	dbLabelProd  = "prod"
	dbLabelStg   = "stg"
	dbEnginePG   = "postgres"
	dbScopeWS    = "workspace"
	dbScopeGlob  = "global"
	dbPlainQuery = "SELECT 1"
)

// dbToolFixture serves the five fugue_db_* tools through the production
// SessionToolService over a real host database service and the PostgreSQL
// service container of the PR workflow.
type dbToolFixture struct {
	*toolFixture
	hp     *HostProcess
	clk    *clock.Fake
	logs   *testutil.SyncBuffer
	gen    ids.Generator
	drops  []func()
	host   string
	port   int
	prefix string
}

// livePostgresAddr is the PostgreSQL of the PR workflow; the test returns early
// without it, and fails when FUGUE_TEST_REQUIRE_DB is set.
func livePostgresAddr(t *testing.T) (host string, port int, ok bool) {
	t.Helper()
	env := config.ProcessEnv{}
	addr, found := env.Lookup("FUGUE_TEST_POSTGRES_ADDR")
	if !found || addr == "" {
		if _, required := env.Lookup("FUGUE_TEST_REQUIRE_DB"); required {
			t.Fatal("FUGUE_TEST_POSTGRES_ADDR is not set but FUGUE_TEST_REQUIRE_DB is")
		}
		return "", 0, false
	}
	host, portText, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	port, err = strconv.Atoi(portText)
	if err != nil {
		t.Fatal(err)
	}
	return host, port, true
}

// newDBToolFixture reports false, and the test ends early, without the service
// container (fails instead when FUGUE_TEST_REQUIRE_DB is set).
func newDBToolFixture(t *testing.T) (*dbToolFixture, bool) {
	t.Helper()
	host, port, ok := livePostgresAddr(t)
	if !ok {
		return nil, false
	}
	clk := clock.NewFake(time.Date(2026, 12, 13, 9, 0, 0, 0, time.UTC))
	hp := startAppStateHost(t, cheapVaultDataDir(t), clk)
	closeAppStateHost(t, hp)
	unlockCheapVault(t, hp)
	h := fnv.New32a()
	if _, err := h.Write([]byte(t.Name())); err != nil {
		t.Fatal(err)
	}
	f := &dbToolFixture{
		toolFixture: newToolFixture(t), hp: hp, clk: clk, logs: &testutil.SyncBuffer{}, host: host, port: port,
		gen:    ids.NewUUIDv7(clk, ids.NewDeterministic("db-tools")),
		prefix: "fug296a_" + strconv.Itoa(os.Getpid()) + "_" + strconv.FormatUint(uint64(h.Sum32()), 16) + "_",
	}
	for id, ws := range map[string]string{dbSessA: testWorkspaceID, dbSessB: testWorkspaceID, dbSessOther: dbWSOther, dbSessNoWS: ""} {
		f.records.sessions[id] = vendorstore.Session{ID: id, Vendor: VendorClaude, Role: roleLead, State: vendorstore.StateStarting, ApprovalMode: vendorstore.ApprovalAsk, WorkspaceID: ws}
	}
	f.records.sessions[dbSessPlan] = vendorstore.Session{ID: dbSessPlan, Vendor: VendorClaude, Role: roleLead, State: vendorstore.StateStarting, ApprovalMode: vendorstore.ApprovalPlan, WorkspaceID: testWorkspaceID}
	f.svc.tools = map[string]*FugueTool{}
	for _, tool := range databaseAgentTools(&agentDBDeps{
		svc: hp.rt.databaseService.svc, records: f.records, inter: f.inter, ids: f.gen,
		clock: clk, logger: slog.New(redactJSON(f.logs)),
		// dbSessB is a member of the team dbSessA leads: they share one budget.
		rootOf: func(_ context.Context, id string) string {
			if id == dbSessB {
				return dbSessA
			}
			return id
		},
	}) {
		f.svc.tools[tool.Name] = tool
	}
	return f, true
}

func redactJSON(w *testutil.SyncBuffer) slog.Handler {
	return slog.NewJSONHandler(w, &slog.HandlerOptions{Level: slog.LevelDebug})
}

func (f *dbToolFixture) db() *database.Service { return f.hp.rt.databaseService.svc }

// save stores a connection to the live server with a label and a scope.
func (f *dbToolFixture) save(t *testing.T, name, label string, scope database.Scope) database.Connection {
	t.Helper()
	c, err := f.db().Save(t.Context(), &database.SaveInput{
		Config: database.Connection{
			Name: name, Engine: database.EnginePostgres, Host: f.host, Port: f.port, Database: liveDBName, User: liveDBUser,
			Auth: database.AuthUserPassword, SaveMode: database.SaveForever, SSL: database.SSL{Mode: database.SSLDisable},
			EnvLabel: label, WarnBeforeProdWrites: true, Scope: scope,
		},
		Secrets: database.Secrets{Password: redact.NewSecret(liveDBPhr)},
	})
	if err != nil {
		t.Fatalf("Save(%s): %v", name, err)
	}
	return c
}

// relabel saves the connection again with another label.
func (f *dbToolFixture) relabel(t *testing.T, c *database.Connection, label string) {
	t.Helper()
	c.EnvLabel = label
	if _, err := f.db().Save(context.WithoutCancel(t.Context()), &database.SaveInput{Config: *c, Secrets: database.Secrets{Password: redact.NewSecret(liveDBPhr)}}); err != nil {
		t.Fatal(err)
	}
}

// sql runs setup SQL as the user would, in a session of its own.
func (f *dbToolFixture) sql(t *testing.T, connID string, statements ...string) {
	t.Helper()
	ctx := context.WithoutCancel(t.Context())
	sess, err := f.db().OpenSession(ctx, connID, testWorkspaceID)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := f.db().CloseSession(ctx, sess.ID, testWorkspaceID); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	for _, s := range statements {
		out, runErr := f.db().RunQuery(ctx, &database.RunInput{SessionID: sess.ID, WorkspaceID: testWorkspaceID, SQL: s})
		if runErr != nil || (len(out.Results) > 0 && out.Results[len(out.Results)-1].Err != nil) {
			t.Fatalf("setup %.60q: %v %+v", s, runErr, out)
		}
	}
}

// table makes a table of the test and drops it afterwards.
func (f *dbToolFixture) table(t *testing.T, connID, suffix, columns string, rows ...string) string {
	t.Helper()
	name := f.prefix + suffix
	f.sql(t, connID, "DROP TABLE IF EXISTS "+name, "CREATE TABLE "+name+" ("+columns+")")
	// The host runs on the test's context, which ends before cleanups run, so the
	// table is dropped by the test itself (defer f.dropTables()).
	f.drops = append(f.drops, func() { f.sql(t, connID, "DROP TABLE IF EXISTS "+name) })
	for _, r := range rows {
		f.sql(t, connID, "INSERT INTO "+name+" VALUES ("+r+")")
	}
	return name
}

// dropTables drops the tables of the test; call it with defer.
func (f *dbToolFixture) dropTables() {
	for _, drop := range f.drops {
		drop()
	}
}

// scalar reads one value as the user would.
func (f *dbToolFixture) scalar(t *testing.T, connID, query string) string {
	t.Helper()
	ctx := context.WithoutCancel(t.Context())
	sess, err := f.db().OpenSession(ctx, connID, testWorkspaceID)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if closeErr := f.db().CloseSession(ctx, sess.ID, testWorkspaceID); closeErr != nil {
			t.Error(closeErr)
		}
	}()
	out, err := f.db().RunQuery(ctx, &database.RunInput{SessionID: sess.ID, WorkspaceID: testWorkspaceID, SQL: query})
	if err != nil || len(out.Results) != 1 || len(out.Results[0].Rows) != 1 {
		t.Fatalf("scalar %.60q: %v %+v", query, err, out)
	}
	v := out.Results[0].Rows[0][0]
	if v.Kind == database.KindInt {
		return strconv.FormatInt(v.Int, 10)
	}
	return v.Text
}

// call runs a tool of a session and decodes the answer.
func (f *dbToolFixture) call(t *testing.T, session, name, args string) (FugueToolResult, dbAnswer) {
	t.Helper()
	binding, _ := f.attach(t, session, roleLead)
	res, err := f.svc.Call(t.Context(), binding, name, []byte(args))
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return res, decodeAnswer(t, &res)
}

// dbAnswer is the JSON every fugue_db_* answer carries.
type dbAnswer struct {
	Status  string          `json:"status"`
	Notice  string          `json:"notice"`
	Code    string          `json:"code"`
	Message string          `json:"message"`
	Retry   int             `json:"retry_after_seconds"`
	Data    json.RawMessage `json:"data"`
}

func decodeAnswer(t *testing.T, res *FugueToolResult) dbAnswer {
	t.Helper()
	var a dbAnswer
	if err := json.Unmarshal([]byte(res.Text), &a); err != nil {
		t.Fatalf("answer %q is not JSON: %v", res.Text, err)
	}
	return a
}

type dbRows struct {
	Columns  []struct{ Name, Type string } `json:"columns"`
	Rows     [][]*string                   `json:"rows"`
	RowCount int                           `json:"row_count"`
	Total    *int64                        `json:"total_rows"`
	Trunc    bool                          `json:"truncated"`
	Affected *int64                        `json:"rows_affected"`
	Error    *struct {
		Code    string `json:"code"`
		Message string `json:"server_message"`
	} `json:"error"`
}

func (a *dbAnswer) rows(t *testing.T) dbRows {
	t.Helper()
	var r dbRows
	if err := json.Unmarshal(a.Data, &r); err != nil {
		t.Fatalf("data %s: %v", a.Data, err)
	}
	return r
}

// asyncCall is a tool call that waits for the user.
type asyncCall struct {
	res  FugueToolResult
	err  error
	done chan struct{}
}

// startExecute runs fugue_db_execute as a session and leaves it waiting for the user.
func (f *dbToolFixture) startExecute(t *testing.T, args string) *asyncCall {
	t.Helper()
	binding, _ := f.attach(t, dbSessA, roleLead)
	c := &asyncCall{done: make(chan struct{})}
	supervise.Go(t.Context(), "test.db-tool-call", func(ctx context.Context) error {
		defer close(c.done)
		c.res, c.err = f.svc.Call(ctx, binding, dbExecuteToolName, []byte(args))
		return nil
	})
	return c
}

func (c *asyncCall) wait(t *testing.T) dbAnswer {
	t.Helper()
	<-c.done
	if c.err != nil {
		t.Fatal(c.err)
	}
	return decodeAnswer(t, &c.res)
}

func jsonArgs(t *testing.T, kv ...string) string {
	t.Helper()
	m := map[string]string{}
	for i := 0; i+1 < len(kv); i += 2 {
		m[kv[i]] = kv[i+1]
	}
	raw, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

func contains(text string, parts ...string) bool {
	for _, p := range parts {
		if strings.Contains(text, p) {
			return true
		}
	}
	return false
}
