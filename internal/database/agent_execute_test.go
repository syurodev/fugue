package database

import (
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

func (a *agentFixture) execute(p *fakeApprover, sql string) (AgentResult, error) {
	a.t.Helper()
	return a.svc.AgentExecute(a.t.Context(), &AgentExecuteInput{AgentInput: *a.in(sql), Approver: p})
}

func (a *agentFixture) setLabel(label string) {
	a.t.Helper()
	a.relabel(label)
}

const planJSON = `[{"Plan":{"Node Type":"ModifyTable","Plan Rows":7}}]`

func (a *agentFixture) scriptEstimate() {
	a.driver.script = func(c *fakeConn) {
		c.script("EXPLAIN (FORMAT JSON) "+deleteOne, &fakeScript{cols: []ResultColumn{{Name: "QUERY PLAN"}}, rows: [][]Value{{{Kind: KindJSON, Text: planJSON}}}})
		c.script(deleteOne, &fakeScript{done: Done{RowsAffected: 1, HasRowsAffected: true}})
	}
}

// A write on dev, uat or stg always goes to a card: the full SQL, the kind, the
// estimate and the session; it runs only after the approval is spent, on a
// connection that is not READ ONLY.
func TestFug296ExecuteAlwaysAsksAndRunsAfterApproval(t *testing.T) {
	t.Parallel()
	for _, label := range []string{labelDev, labelUat, labelStg} {
		t.Run(label, func(t *testing.T) {
			t.Parallel()
			a := newAgentFixture(t)
			a.scriptEstimate()
			a.setLabel(label)
			p := newFakeApprover()
			res, err := a.execute(p, deleteOne+";")
			if err != nil || res.Err != nil || !res.HasRowsAffected || res.RowsAffected != 1 {
				t.Fatalf("AgentExecute = %+v, %v", res, err)
			}
			if p.asked() != 1 || p.claims != 1 {
				t.Fatalf("asked %d, claimed %d", p.asked(), p.claims)
			}
			card := p.cards[0]
			want := AgentCard{
				ConnectionID: a.conn.ID, ConnectionName: "orders-db", Engine: EnginePostgres, Label: label, Kind: classify.Write,
				VisibleSQL: deleteOne, EstimatedRows: 7, SessionID: agentSession, WorkspaceID: testWS,
				Digest: AgentDigest(agentSession, a.conn.ID, deleteOne),
			}
			if diff := cmp.Diff(want, *card); diff != "" {
				t.Fatalf("card (-want +got):\n%s", diff)
			}
			ran := a.seen()
			last := ran[len(ran)-1]
			if diff := cmp.Diff([]string{"SET statement_timeout = 30000", pgRolePrivilegeSQL, deleteOne}, last); diff != "" {
				t.Fatalf("the write connection (-want +got):\n%s", diff)
			}
		})
	}
}

// Prod and every label that is not dev, uat or stg are refused at once: no card
// is shown and nothing reaches the server.
func TestFug296ExecuteRefusesProdAndUnknownLabelsAtOnce(t *testing.T) {
	t.Parallel()
	for _, label := range []string{labelProd, "qa", "production"} {
		t.Run(label, func(t *testing.T) {
			t.Parallel()
			a := newAgentFixture(t)
			a.scriptEstimate()
			a.setLabel(label)
			p := newFakeApprover()
			_, err := a.execute(p, deleteOne)
			wantRefused(t, err, "label")
			if p.asked() != 0 || len(a.seen()) != 0 {
				t.Fatalf("a refused write asked %d times and opened %d connections", p.asked(), len(a.seen()))
			}
		})
	}
}

// The label is read again when the approval comes back: a label that changed while
// the user decided voids it, to prod or to any other, and so does any edit.
func TestFug296ExecuteRechecksTheLabelAfterApproval(t *testing.T) {
	t.Parallel()
	for _, to := range []string{labelProd, "qa", labelStg} {
		t.Run(to, func(t *testing.T) {
			t.Parallel()
			a := newAgentFixture(t)
			a.scriptEstimate()
			p := newFakeApprover()
			p.onApprove = func() { a.relabel(to) }
			_, err := a.execute(p, deleteOne)
			wantRefused(t, err, "changed")
			if a.reached(deleteOne) {
				t.Fatal("the write ran after the label changed")
			}
			if p.claims != 0 {
				t.Fatal("the approval was spent on a refused write")
			}
		})
	}
}

// A user who says no gets no write; an approval that does not fit the statement
// is refused and the statement does not run.
func TestFug296ExecuteDenialAndApprovalBinding(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.scriptEstimate()
	p := newFakeApprover()
	p.deny = true
	_, err := a.execute(p, deleteOne)
	wantCode(t, err, errcode.DatabaseAgentDenied)
	if a.reached(deleteOne) {
		t.Fatal("a denied write ran")
	}
	// An approval issued for another statement, connection or session does not
	// open this one: Claim gets the digest of what is about to run.
	p2 := newFakeApprover()
	other := &fakeApprover{issued: map[string]string{}, spent: map[string]bool{}}
	for _, mine := range []string{
		AgentDigest(agentSession, a.conn.ID, "DELETE FROM orders WHERE id = 2"),
		AgentDigest(agentSession, "another-connection", deleteOne),
		AgentDigest("another-session", a.conn.ID, deleteOne),
	} {
		if err := p2.Claim("token-x", mine); err == nil {
			t.Fatalf("a token nobody issued was accepted for %s", mine)
		}
		other.issued["t"] = AgentDigest(agentSession, a.conn.ID, deleteOne)
		if err := other.Claim("t", mine); err == nil {
			t.Fatalf("an approval for the statement opened %s", mine)
		}
	}
	// Once spent, it is spent.
	other.issued["t"] = AgentDigest(agentSession, a.conn.ID, deleteOne)
	if err := other.Claim("t", AgentDigest(agentSession, a.conn.ID, deleteOne)); err != nil {
		t.Fatal(err)
	}
	if err := other.Claim("t", AgentDigest(agentSession, a.conn.ID, deleteOne)); err == nil {
		t.Fatal("an approval was used twice")
	}
}

// A statement that cannot be proven a write, or is not allowed on this tool, never
// reaches a card.
func TestFug296ExecuteRefusesWhatIsNotAWrite(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	p := newFakeApprover()
	for _, sql := range []string{
		selectOne, "DELETE FROM t; DELETE FROM u", "SET ROLE x", "COPY t FROM PROGRAM 'id'", sqlDoBlock,
		"INSERT INTO t SELECT pg_read_file('/etc/passwd')", "", sqlCall,
	} {
		_, err := a.execute(p, sql)
		wantRefused(t, err, "")
	}
	if p.asked() != 0 || len(a.seen()) != 0 {
		t.Fatalf("a refused statement asked %d times, opened %d connections", p.asked(), len(a.seen()))
	}
	_, err := a.svc.AgentExecute(t.Context(), &AgentExecuteInput{AgentInput: *a.in(deleteOne)})
	wantCode(t, err, errcode.FailedPrecondition)
}

// An untrusted connection stops the write before the card: nothing is asked.
func TestFug296ExecuteOnAnUntrustedConnectionAsksNothing(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	a.driver.script = func(c *fakeConn) { c.setUntrusted(true) }
	p := newFakeApprover()
	_, err := a.execute(p, deleteOne)
	wantRefused(t, err, "character set")
	if p.asked() != 0 || a.reached(deleteOne) {
		t.Fatal("an untrusted connection reached the card or the statement")
	}
}

// The card shows control and bidi characters of the statement and never cuts it.
func TestFug296CardShowsHiddenCharacters(t *testing.T) {
	t.Parallel()
	a := newAgentFixture(t)
	p := newFakeApprover()
	sql := "DELETE FROM orders WHERE note = 'a\u202eb\u0007' /* x */"
	if _, err := a.execute(p, sql); err != nil {
		t.Fatal(err)
	}
	got := p.cards[0].VisibleSQL
	if strings.ContainsAny(got, "\u202e\u0007") || !strings.Contains(got, `\u{202E}`) || !strings.Contains(got, `\u{0007}`) {
		t.Fatalf("visible SQL = %q", got)
	}
	long := "DELETE FROM orders WHERE note = '" + strings.Repeat("y", 40000) + "'"
	if _, err := a.execute(p, long); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(p.cards[1].VisibleSQL, strings.Repeat("y", 40000)) {
		t.Fatal("a long statement was cut on the card")
	}
}

// Visibility: a workspace sees the global connections and its own, never another
// workspace's, and names an ambiguous one by its id.
func TestFug296ConnectionsAreScopedToTheWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	g := f.saveWithPassword(ptr(pgConn("global-db")))
	mine := f.saveWithPassword(ptr(wsConn(connMine, testWS)))
	other := f.saveWithPassword(ptr(wsConn("theirs", "ws-other")))
	got, err := f.svc.AgentConnections(t.Context(), testWS)
	if err != nil {
		t.Fatal(err)
	}
	want := []AgentConnection{
		{ID: g.ID, Name: "global-db", Engine: EnginePostgres, Label: labelDev, Global: true},
		{ID: mine.ID, Name: connMine, Engine: EnginePostgres, Label: labelDev},
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("connections (-want +got):\n%s", diff)
	}
	for _, c := range got {
		if c.ID == other.ID {
			t.Fatal("another workspace's connection is visible")
		}
	}
	_, err = f.svc.AgentQuery(t.Context(), &AgentInput{Connection: other.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: selectOne})
	wantRefused(t, err, "visible")
	_, err = f.svc.AgentConnections(t.Context(), "")
	wantRefused(t, err, "workspace")
}

func ptr[T any](v T) *T { return &v }
