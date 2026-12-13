package database

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Layer 4: the statement runs in a READ ONLY transaction with a timeout, which is
// always rolled back, on a connection that is closed afterwards.
func TestFug296ReadRunsInAReadOnlyTransactionAndRollsBack(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	res, err := a.query(selectOne)
	if err != nil || res.Err != nil {
		t.Fatalf("AgentQuery = %+v, %v", res, err)
	}
	want := []string{sqlBeginRO, sqlSetLocal, pgRolePrivilegeSQL, selectOne, sqlRollback}
	if diff := cmp.Diff([][]string{want}, a.seen()); diff != "" {
		t.Fatalf("statements (-want +got):\n%s", diff)
	}
	select {
	case <-a.driver.conn(0).discarded:
	default:
		t.Fatal("the agent connection was not closed after the call")
	}
}

// An agent never uses the connection of a user's session, and each call gets a
// connection of its own: nothing a call does can be seen by the next.
func TestFug296EveryCallHasAFreshConnectionAndNoStateCarriesOver(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	user := a.openSession(a.conn.ID)
	for range 3 {
		if _, err := a.query(selectOne); err != nil {
			t.Fatal(err)
		}
	}
	a.driver.mu.Lock()
	n := len(a.driver.conns)
	a.driver.mu.Unlock()
	if n != 4 {
		t.Fatalf("%d connections, want the user's session and three of the agent's", n)
	}
	if got := a.driver.conn(0).executed(); len(got) != 0 {
		t.Fatalf("the user's session was used by the agent: %v", got)
	}
	for i := 1; i < 4; i++ {
		select {
		case <-a.driver.conn(i).discarded:
		default:
			t.Fatalf("agent connection %d stayed open", i)
		}
		if diff := cmp.Diff([]string{sqlBeginRO, sqlSetLocal, pgRolePrivilegeSQL, selectOne, sqlRollback}, a.driver.conn(i).executed()); diff != "" {
			t.Fatalf("connection %d (-want +got):\n%s", i, diff)
		}
	}
	if user.ID == "" {
		t.Fatal("no user session")
	}
}

// A SET never reaches a connection through the agent tools, and one that did
// (through the hook below the classifier) dies with its connection.
func TestFug296SetIsRefusedAndNothingLeaksBetweenCalls(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	for _, sql := range []string{"SET statement_timeout = 0", sqlResetAll, "DISCARD ALL", "SET ROLE postgres", "PREPARE p AS SELECT 1", "EXECUTE p", sqlDoBlock, sqlCall} {
		_, err := a.query(sql)
		wantRefused(t, err, "")
		if a.reached(sql) {
			t.Fatalf("%q reached a connection", sql)
		}
	}
	// Through the hook (no classifier): the SET runs on the connection of one call.
	conn, getErr := a.svc.Get(t.Context(), a.conn.ID, testWS)
	if getErr != nil {
		t.Fatal(getErr)
	}
	c1, release1, err := a.svc.openAgentConn(t.Context(), &conn, testWS)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := a.svc.runAgentStatement(t.Context(), &conn, c1, "SET search_path = evil", true, a.svc.agentLimits()); err != nil {
		t.Fatal(err)
	}
	release1()
	if got := a.firstCell(selectOne); got != "1" {
		t.Fatalf("the next call = %q", got)
	}
	last := a.seen()[len(a.seen())-1]
	if strings.Contains(strings.Join(last, "|"), "evil") {
		t.Fatalf("the next call's connection saw the SET: %v", last)
	}
}

// The trust check runs before every statement; an untrusted connection refuses
// and the agent's SQL never reaches it.
func TestFug296UntrustedConnectionRefuses(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.driver.script = func(c *fakeConn) { c.setUntrusted(true) }
	_, err := a.query(selectOne)
	wantRefused(t, err, "character set")
	_, err = a.svc.AgentExplain(t.Context(), a.in(selectOne))
	wantRefused(t, err, "character set")
	if a.reached(selectOne) || a.reached("EXPLAIN "+selectOne) {
		t.Fatalf("the statement reached an untrusted connection: %v", a.seen())
	}
	// A view of the state that cannot be read is untrusted too.
	b := newAgentFixture(t)
	b.driver.script = func(c *fakeConn) { c.refreshErr = errcode.New(errcode.Internal, "state unreadable") }
	_, err = b.query(selectOne)
	wantRefused(t, err, "character set")
	if b.reached(selectOne) {
		t.Fatal("the statement reached a connection whose state could not be read")
	}
}

func (a *agentFixture) capScripts() {
	a.driver.script = func(c *fakeConn) {
		c.script("SELECT many", &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(1000)})
		wide := make([][]Value, 100)
		for i := range wide {
			wide[i] = []Value{{Kind: KindText, Text: strings.Repeat("x", 3000)}}
		}
		c.script("SELECT wide", &fakeScript{cols: []ResultColumn{{Name: "w"}}, rows: wide})
		c.script("SELECT few", &fakeScript{cols: []ResultColumn{{Name: "n"}}, rows: intRows(3)})
	}
}

func TestFug296RowCap(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.capScripts()
	res, err := a.query("SELECT many")
	if err != nil || res.Err != nil || len(res.Rows) != AgentMaxRows || !res.Truncated || res.TotalRows != -1 {
		t.Fatalf("many: %d rows, truncated %v, total %d, %v %+v", len(res.Rows), res.Truncated, res.TotalRows, err, res.Err)
	}
	res, err = a.query("SELECT few")
	if err != nil || res.Truncated || len(res.Rows) != 3 || res.TotalRows != 3 {
		t.Fatalf("few: %+v, %v", res, err)
	}
}

func TestFug296ByteCap(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.capScripts()
	res, err := a.query("SELECT wide")
	if err != nil || res.Err != nil || !res.Truncated || len(res.Rows) == 0 || len(res.Rows) >= 100 {
		t.Fatalf("wide: %d rows, truncated %v, %v", len(res.Rows), res.Truncated, err)
	}
	raw, merr := json.Marshal(res.Rows)
	if merr != nil || len(raw) > AgentMaxBytes {
		t.Fatalf("the rows are %d bytes (%v), over the %d cap", len(raw), merr, AgentMaxBytes)
	}
}

func text(s string) Value { return Value{Kind: KindText, Text: s, Len: int64(len(s))} }

// sensitiveFixture is a connection that marks two column patterns sensitive.
func newSensitiveFixture(t *testing.T) *agentFixture {
	t.Helper()
	a := newAgentFixture(t)
	c := a.conn
	c.SensitiveColumns = []string{"public.users.secret_col", "*.users.api_*"}
	a.conn = a.saveWithPassword(&c)
	a.driver.script = func(f *fakeConn) {
		f.script("SELECT traced", &fakeScript{
			cols: []ResultColumn{
				{Name: "email", SourceSchema: schemaPublic, SourceTable: tableUsers, SourceColumn: "email", SourceRelKind: "r"},
				{Name: colSecret, SourceSchema: schemaPublic, SourceTable: tableUsers, SourceColumn: colSecret, SourceRelKind: "r"},
			},
			rows: [][]Value{{text("a@example.internal"), text("not-a-real-value")}, {{}, {}}},
		})
		f.script("SELECT api_handle FROM users", &fakeScript{cols: []ResultColumn{{Name: "api_handle"}, {Name: "x"}}, rows: [][]Value{{text("tok"), text("y")}}})
		f.script("SELECT lower(api_handle) AS t FROM users", &fakeScript{cols: []ResultColumn{{Name: "t"}}, rows: [][]Value{{text("tok")}}})
		f.script("SELECT 1 AS other", &fakeScript{cols: []ResultColumn{{Name: colOther}}, rows: [][]Value{{text(visibleCell)}}})
		f.script("SELECT err", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "22P02", "bad input near "+fakeAWSKey(), 0, &Spec{})})
	}
	return a
}

// firstCell is the first cell of the first row an agent gets for sql.
func (a *agentFixture) firstCell(sql string) string {
	a.t.Helper()
	res, err := a.query(sql)
	if err != nil || res.Err != nil || len(res.Rows) == 0 || res.Rows[0][0] == nil {
		a.t.Fatalf("%q: %+v, %v", sql, res, err)
	}
	return *res.Rows[0][0]
}

// Layer 6: secrets by shape, and the column the server traced to a sensitive one.
func TestFug296RedactionOfShapesAndTracedColumns(t *testing.T) {
	t.Parallel()
	a := newSensitiveFixture(t)
	res, err := a.query("SELECT traced")
	if err != nil || res.Err != nil {
		t.Fatalf("%v %+v", err, res.Err)
	}
	got := make([][]string, 0, len(res.Rows))
	for _, row := range res.Rows {
		var r []string
		for _, cell := range row {
			if cell == nil {
				r = append(r, nullCell)
				continue
			}
			r = append(r, *cell)
		}
		got = append(got, r)
	}
	want := [][]string{
		{"a@example.internal", maskedCol},
		{nullCell, maskedCol},
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("rows (-want +got):\n%s", diff)
	}
}

// MySQL-style columns with no source, and a computed value that names a
// sensitive column, are masked too; an unrelated column is not.
func TestFug296RedactionOfUntracedSensitiveColumns(t *testing.T) {
	t.Parallel()
	a := newSensitiveFixture(t)
	for sql, want := range map[string]string{
		"SELECT api_handle FROM users":             "«redacted:api_handle»",
		"SELECT lower(api_handle) AS t FROM users": "«redacted:t»",
		"SELECT 1 AS other":                        "«redacted:other»",
	} {
		if got := a.firstCell(sql); got != want {
			t.Errorf("%q = %q, want %q", sql, got, want)
		}
	}
}

func TestFug296ErrorTextIsRedacted(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.driver.script = func(f *fakeConn) {
		f.script("SELECT err", &fakeScript{err: newQueryError(errcode.DatabaseQueryFailed, "22P02", "bad input near "+fakeAWSKey(), 0, &Spec{})})
	}
	res, err := a.query("SELECT err")
	if err != nil || res.Err == nil || strings.Contains(res.Err.Message, fakeAWSKey()) || !strings.Contains(res.Err.Message, "[secret:aws-access-key]") {
		t.Fatalf("error text = %+v, %v", res.Err, err)
	}
}

// The host's known secrets are masked too, by the port the app plugs in.
func TestFug296KnownSecretsAreMasked(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.opts.MaskSecrets = func(s string) string { return strings.ReplaceAll(s, "vault-held-value-123", "[known]") }
	f.svc = f.build()
	c := f.sessionConn("known")
	f.driver.script = func(fc *fakeConn) {
		fc.script("SELECT v", &fakeScript{cols: []ResultColumn{{Name: "v"}}, rows: [][]Value{{{Kind: KindText, Text: "x vault-held-value-123 y"}}}})
	}
	res, err := f.svc.AgentQuery(t.Context(), &AgentInput{Connection: c.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: "SELECT v"})
	if err != nil || *res.Rows[0][0] != "x [known] y" {
		t.Fatalf("%v %+v", err, res)
	}
}

// Every agent statement is in the history with its source, sealed like the rest.
func TestFug296AgentStatementsAreInTheHistoryAsAgent(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	if _, err := a.query("SELECT 'marker-fug296'"); err != nil {
		t.Fatal(err)
	}
	list, err := a.svc.ListHistory(t.Context(), a.conn.ID, testWS, "marker-fug296", 10)
	if err != nil || len(list) != 1 || list[0].Source != SourceAgent {
		t.Fatalf("history = %+v, %v", list, err)
	}
}

// The agent calls are bounded on the host: a call past the concurrency limit is
// refused before it opens a connection.
func TestFug296ConcurrencyLimit(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	for range AgentMaxConcurrent {
		a.svc.agentSlots <- struct{}{}
	}
	_, err := a.query(selectOne)
	wantCode(t, err, errcode.Unavailable)
	if len(a.seen()) != 0 {
		t.Fatal("a connection was opened past the limit")
	}
}

// Secret shapes are masked in every cell of a connection (AWS keys, JWTs).
func TestFug296SecretShapesAreMaskedInCells(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.scriptRows("SELECT shapes", []ResultColumn{{Name: "aws"}, {Name: "jwt"}}, text(fakeAWSKey()), text(fakeJWT()))
	res, err := a.query("SELECT shapes")
	if err != nil || res.Err != nil || *res.Rows[0][0] != "[secret:aws-access-key]" || *res.Rows[0][1] != "[secret:jwt]" {
		t.Fatalf("shapes = %+v, %v", res, err)
	}
}
