package app

import (
	"context"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/database"
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// answerCard waits for the card a write raises and answers it.
func (f *dbToolFixture) answerCard(t *testing.T, outcome string) PendingInteractionView {
	t.Helper()
	view := f.awaitPrompt(t)
	if err := f.answer(t, &view, outcome); err != nil {
		t.Fatal(err)
	}
	return view
}

// An agent's write always raises a card with the whole statement, its kind, the
// estimate, the connection, its label and the session; it runs once, after the
// user allowed it, and never when the user denied it.
func TestFug296ExecuteAsksWithTheWholeStatementAndRunsOnceAllowed(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	c := f.save(t, "stg-db", dbLabelDev, database.Scope{Kind: database.ScopeGlobal})
	defer f.dropTables()
	tbl := f.table(t, c.ID, "exec", "id int, note text", "1, 'old'", "2, 'old'")
	update := "UPDATE " + tbl + " SET note = 'new' WHERE note = 'old' /* \u202e */"
	call := f.startExecute(t, jsonArgs(t, "connection", c.ID, "sql", update))
	view := f.answerCard(t, OutcomeAllowedOnce)
	ans := call.wait(t)
	rows := ans.rows(t)
	if ans.Status != "ok" || rows.Affected == nil || *rows.Affected != 2 {
		t.Fatalf("answer = %+v", call.res)
	}
	assertWriteCard(t, &view, tbl)
	if f.scalar(t, c.ID, "SELECT count(*) FROM "+tbl+" WHERE note = 'new'") != "2" {
		t.Fatal("the allowed write did not run")
	}
}

// A write the user denies does not run.
func TestFug296ExecuteDeniedDoesNotRun(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	c := f.save(t, "denied-db", dbLabelDev, database.Scope{Kind: database.ScopeGlobal})
	defer f.dropTables()
	tbl := f.table(t, c.ID, "denied", "id int", "1", "2")
	deny := f.startExecute(t, jsonArgs(t, "connection", c.ID, "sql", "DELETE FROM "+tbl))
	f.answerCard(t, OutcomeDenied)
	if got := deny.wait(t); got.Code != string(errcode.DatabaseAgentDenied) || !deny.res.IsError {
		t.Fatalf("a denied write = %+v", deny.res)
	}
	if f.scalar(t, c.ID, "SELECT count(*) FROM "+tbl) != "2" {
		t.Fatal("a denied write ran")
	}
}

// assertWriteCard checks what the user is shown for the write of the test above.
func assertWriteCard(t *testing.T, view *PendingInteractionView, tbl string) {
	t.Helper()
	for _, want := range []string{"stg-db", "[dev, postgres]", "Kind: write", "estimated rows: about", "Session: claude #db-a", "UPDATE " + tbl, `\u{202E}`} {
		if !strings.Contains(view.Summary, want) {
			t.Errorf("the card lacks %q:\n%s", want, view.Summary)
		}
	}
	if strings.Contains(view.Summary, "\u202e") {
		t.Error("a bidi control reached the card as it is")
	}
	if view.Kind != string(interaction.KindConfirm) || view.Risk != "write" || view.EnvTag != dbLabelDev || view.Tool != dbExecuteToolName {
		t.Fatalf("card = %+v", view)
	}
	if slices.Contains(view.OfferedOutcomes, OutcomeAllowedSession) || !slices.Contains(view.OfferedOutcomes, OutcomeAllowedOnce) {
		t.Fatalf("offers = %v: a write is never granted for a session", view.OfferedOutcomes)
	}
}

// prod and a label that is not dev, uat or stg are refused at once: no card, no
// connection to the server.
func TestFug296ExecuteRefusesProdAndUnknownLabelsAtOnce(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	for _, label := range []string{dbLabelProd, "qa-lab"} {
		c := f.save(t, "db-"+label, label, database.Scope{Kind: database.ScopeGlobal})
		res, ans := f.call(t, dbSessA, dbExecuteToolName, jsonArgs(t, "connection", c.ID, "sql", "DELETE FROM never_made"))
		if !res.IsError || ans.Code != string(errcode.DatabaseAgentRefused) || !strings.Contains(ans.Message, "label") {
			t.Fatalf("%s: %+v", label, res)
		}
	}
	if n := len(f.inter.currentPendingViews()); n != 0 {
		t.Fatalf("%d cards for a refused write", n)
	}
}

// A label that changes while the user decides voids the approval.
func TestFug296ExecuteLabelChangedBetweenApprovalAndExecution(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	c := f.save(t, "toctou", dbLabelDev, database.Scope{Kind: database.ScopeGlobal})
	defer f.dropTables()
	tbl := f.table(t, c.ID, "toctou", "id int", "1")
	call := f.startExecute(t, jsonArgs(t, "connection", c.ID, "sql", "DELETE FROM "+tbl))
	view := f.awaitPrompt(t)
	f.relabel(t, &c, dbLabelProd)
	if err := f.answer(t, &view, OutcomeAllowedOnce); err != nil {
		t.Fatal(err)
	}
	ans := call.wait(t)
	if !call.res.IsError || ans.Code != string(errcode.DatabaseAgentRefused) || !strings.Contains(ans.Message, "changed") {
		t.Fatalf("answer = %+v", call.res)
	}
	if f.scalar(t, c.ID, "SELECT count(*) FROM "+tbl) != "1" {
		t.Fatal("the write ran after the label became prod")
	}
	// The table is dropped as the user, who needs the warning off again.
	f.relabel(t, &c, dbLabelDev)
}

// An approval given after the session ended is not used.
func TestFug296ExecuteAfterTheSessionEndedDoesNotRun(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	c := f.save(t, "ended", dbLabelDev, database.Scope{Kind: database.ScopeGlobal})
	defer f.dropTables()
	tbl := f.table(t, c.ID, "ended", "id int", "1")
	call := f.startExecute(t, jsonArgs(t, "connection", c.ID, "sql", "DELETE FROM "+tbl))
	view := f.awaitPrompt(t)
	f.records.mu.Lock()
	rec := f.records.sessions[dbSessA]
	rec.State = vendorstore.StateClosed
	f.records.sessions[dbSessA] = rec
	f.records.mu.Unlock()
	if err := f.answer(t, &view, OutcomeAllowedOnce); err != nil {
		t.Fatal(err)
	}
	if ans := call.wait(t); !call.res.IsError || ans.Code != string(errcode.DatabaseAgentDenied) {
		t.Fatalf("answer = %+v", call.res)
	}
	if f.scalar(t, c.ID, "SELECT count(*) FROM "+tbl) != "1" {
		t.Fatal("the write ran for a session that had ended")
	}
}

// A session in plan mode runs no write, and a statement that cannot fit the card
// whole is refused rather than cut.
func TestFug296ExecutePlanModeAndOversizedStatements(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	c := f.save(t, "plan", dbLabelDev, database.Scope{Kind: database.ScopeGlobal})
	res, ans := f.call(t, dbSessPlan, dbExecuteToolName, jsonArgs(t, "connection", c.ID, "sql", "DELETE FROM x"))
	if !res.IsError || !strings.Contains(ans.Message, "plan mode") {
		t.Fatalf("plan mode: %+v", res)
	}
	long := "DELETE FROM x WHERE note = '" + strings.Repeat("y", interaction.MaxSummaryBytes) + "'"
	res, ans = f.call(t, dbSessA, dbExecuteToolName, jsonArgs(t, "connection", c.ID, "sql", long))
	if !res.IsError || !strings.Contains(ans.Message, "too long") {
		t.Fatalf("oversized: %+v", res)
	}
	if n := len(f.inter.currentPendingViews()); n != 0 {
		t.Fatalf("%d cards", n)
	}
}

// The approval is a receipt bound to a digest of the statement, the connection and
// the session: the owner refuses it for anything else, and once spent it is gone.
func TestFug296ApprovalIsBoundToStatementConnectionAndSessionAndSingleUse(t *testing.T) {
	t.Parallel()
	f, ok := newDBToolFixture(t)
	if !ok {
		return
	}
	card := func(sql, connID, session string) *database.AgentCard {
		return &database.AgentCard{
			ConnectionID: connID, ConnectionName: "n", Engine: database.EnginePostgres, Label: dbLabelDev, Kind: "write", VisibleSQL: sql,
			EstimatedRows: -1, SessionID: session, WorkspaceID: testWorkspaceID, Digest: database.AgentDigest(session, connID, sql),
		}
	}
	approved := func(sql, connID, session string) (*dbApprover, string, interaction.Binding) {
		p := newDBApprover(f.inter, f.gen, "claude #test", nil)
		done := make(chan string, 1)
		errs := make(chan error, 1)
		supervise.Go(t.Context(), "test.approve", func(ctx context.Context) error {
			token, err := p.Approve(ctx, card(sql, connID, session))
			done <- token
			errs <- err
			return nil
		})
		f.answerCard(t, OutcomeAllowedOnce)
		token := <-done
		if err := <-errs; err != nil {
			t.Fatal(err)
		}
		p.mu.Lock()
		b := p.pending[token]
		p.mu.Unlock()
		return p, token, b
	}
	sql := "DELETE FROM t WHERE id = 1"
	// The owner itself refuses a receipt for another statement, connection or session.
	_, token, binding := approved(sql, "conn-1", dbSessA)
	for name, mut := range map[string]func(b *interaction.Binding){
		"statement":       func(b *interaction.Binding) { b.ArgsDigest = database.AgentDigest(dbSessA, "conn-1", sql+" OR 1=1") },
		"connection":      func(b *interaction.Binding) { b.ArgsDigest = database.AgentDigest(dbSessA, "conn-2", sql) },
		"another session": func(b *interaction.Binding) { b.SessionID = dbSessB },
		"tool":            func(b *interaction.Binding) { b.ToolName = dbQueryToolName },
	} {
		wrong := binding
		mut(&wrong)
		if _, err := f.inter.owner.ClaimReceipt(token, &wrong); err == nil {
			t.Errorf("an approval for another %s was accepted", name)
		}
	}
	// And the approver: the right digest once, then never.
	p, token, _ := approved(sql, "conn-1", dbSessA)
	if err := p.Claim(token, database.AgentDigest(dbSessA, "conn-1", sql)); err != nil {
		t.Fatalf("Claim = %v", err)
	}
	if err := p.Claim(token, database.AgentDigest(dbSessA, "conn-1", sql)); errcode.CodeOf(err) != errcode.DatabaseAgentDenied {
		t.Fatalf("an approval was used twice: %v", err)
	}
	p2, token2, _ := approved(sql, "conn-1", dbSessA)
	if err := p2.Claim(token2, database.AgentDigest(dbSessA, "conn-1", "DELETE FROM t")); errcode.CodeOf(err) != errcode.DatabaseAgentDenied {
		t.Fatalf("an approval for another statement = %v", err)
	}
	if err := p2.Claim(token2, database.AgentDigest(dbSessA, "conn-1", sql)); err == nil {
		t.Fatal("a failed claim left the approval usable")
	}
}
