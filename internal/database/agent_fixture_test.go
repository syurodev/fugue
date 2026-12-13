package database

import (
	"context"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Secrets for the redaction tests are put together here, so no value of this
// shape sits in the source as one literal.
func fakeAWSKey() string { return "AKIA" + "IOSFODNN7EXAMPLE" }

func fakeJWT() string {
	return strings.Join([]string{
		"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
		"eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIn0",
		"SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
	}, ".")
}

const (
	sqlDoBlock    = "DO $$ BEGIN NULL; END $$"
	sqlResetAll   = "RESET ALL"
	sqlInsertT    = "INSERT INTO t VALUES (1)"
	sqlDeleteT    = "DELETE FROM t"
	sqlSetNames   = "SET NAMES latin1"
	caseSelect    = "select"
	caseUpdate    = "update"
	caseDDL       = "ddl"
	caseEmpty     = "empty"
	labelStg      = "stg"
	labelUat      = "uat"
	kindWriteText = "write"
	sqlBeginRO    = "BEGIN READ ONLY"
	sqlSetLocal   = "SET LOCAL statement_timeout = 30000"
	sqlShowTables = "SHOW TABLES"
	sqlShowPath   = "SHOW search_path"
	noteFirst     = "first"
	flavorMaria   = "mariadb"
	colTypeJSON   = "json"
	dateText      = "2026-12-13"
	connMine      = "mine"
	tableUsers    = "users"
	colSecret     = "secret_col"
	maskedCol     = "«redacted:secret_col»"
	colOther      = "other"
	visibleCell   = "visible"
	plainSQL      = "SELECT * FROM plain"
	plainTable    = "plain"
	wildPattern   = "*.*.secret_col"
	ordersTable   = "orders"
	maskedC       = "«redacted:c»"
	nullCell      = "<null>"
	agentSession  = "agent-session-1"
	selectOne     = "SELECT 1"
	deleteOne     = "DELETE FROM orders WHERE id = 1"
)

// agentFixture is a service over the fake driver with one saved connection.
type agentFixture struct {
	*fixture
	conn Connection
}

func newAgentFixture(t *testing.T) *agentFixture {
	t.Helper()
	f := newFixture(t)
	return &agentFixture{fixture: f, conn: f.sessionConn("orders-db")}
}

func (a *agentFixture) in(sql string) *AgentInput {
	return &AgentInput{Connection: a.conn.ID, WorkspaceID: testWS, SessionID: agentSession, SQL: sql}
}

func (a *agentFixture) query(sql string) (AgentResult, error) {
	a.t.Helper()
	return a.svc.AgentQuery(a.t.Context(), a.in(sql))
}

// seen is every statement every agent connection received, connection by
// connection.
func (a *agentFixture) seen() [][]string {
	a.driver.mu.Lock()
	conns := slices.Clone(a.driver.conns)
	a.driver.mu.Unlock()
	out := make([][]string, len(conns))
	for i, c := range conns {
		out[i] = c.executed()
	}
	return out
}

// reached says some connection received exactly this statement.
func (a *agentFixture) reached(sql string) bool {
	for _, conn := range a.seen() {
		if slices.Contains(conn, sql) {
			return true
		}
	}
	return false
}

// relabel saves the connection again with another label, as the user would.
func (a *agentFixture) relabel(label string) {
	a.t.Helper()
	c := a.conn
	c.EnvLabel = label
	a.conn = a.saveWithPassword(&c)
}

// fakeApprover plays the Inbox: it records the card, issues a token bound to
// the card's digest and spends it once.
type fakeApprover struct {
	mu        sync.Mutex
	cards     []*AgentCard
	issued    map[string]string
	spent     map[string]bool
	deny      bool
	onApprove func()
	claims    int
}

func newFakeApprover() *fakeApprover {
	return &fakeApprover{issued: map[string]string{}, spent: map[string]bool{}}
}

func (p *fakeApprover) Approve(_ context.Context, card *AgentCard) (string, error) {
	p.mu.Lock()
	p.cards = append(p.cards, card)
	deny, hook := p.deny, p.onApprove
	token := "token-" + card.Digest[:8]
	p.issued[token] = card.Digest
	p.mu.Unlock()
	if hook != nil {
		hook()
	}
	if deny {
		return "", errcode.New(errcode.DatabaseAgentDenied, "the user denied the statement")
	}
	return token, nil
}

func (p *fakeApprover) Claim(token, digest string) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.claims++
	switch {
	case p.issued[token] == "" || p.issued[token] != digest:
		return errcode.New(errcode.DatabaseAgentDenied, "the approval is for something else")
	case p.spent[token]:
		return errcode.New(errcode.DatabaseAgentDenied, "the approval was spent")
	}
	p.spent[token] = true
	return nil
}

func (p *fakeApprover) asked() int {
	p.mu.Lock()
	defer p.mu.Unlock()
	return len(p.cards)
}
