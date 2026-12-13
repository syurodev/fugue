package database

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// AgentCard is what the user is shown before an agent's write runs. VisibleSQL
// is the whole statement with control and bidi characters made visible; it is
// never cut. EstimatedRows is the server's guess from EXPLAIN, or -1.
type AgentCard struct {
	ConnectionID   string
	ConnectionName string
	Engine         Engine
	Label          string
	Kind           classify.Kind
	VisibleSQL     string
	EstimatedRows  int64
	SessionID      string
	WorkspaceID    string
	// Digest binds an approval to this exact statement, connection and session.
	Digest string
}

// AgentApprover asks the user and issues the approval. It is the Inbox flow of
// the host; the database service never decides on its own that a write may run.
type AgentApprover interface {
	// Approve shows the card and waits for the user. It returns a single-use
	// token, or a DatabaseAgentDenied error when the user said no.
	Approve(ctx context.Context, card *AgentCard) (token string, err error)
	// Claim spends the token for exactly digest. It fails when the token is
	// unknown, was spent, or was issued for another digest.
	Claim(token, digest string) error
}

// AgentExecuteInput is a call of fugue_db_execute.
type AgentExecuteInput struct {
	AgentInput
	Approver AgentApprover
}

// AgentDigest binds an approval to the statement, the connection and the session
// that asked. Any change to one of them is another digest, so another approval.
func AgentDigest(sessionID, connectionID, sql string) string {
	var b strings.Builder
	for _, part := range []string{"fugue-db-execute-v1", sessionID, connectionID, sql} {
		b.WriteString(strconv.Itoa(len(part)) + ":" + part + ";")
	}
	sum := sha256.Sum256([]byte(b.String()))
	return hex.EncodeToString(sum[:])
}

// visibleSQL shows every control, bidi and other format character of sql as a
// \u{XXXX} escape, and a backslash that precedes "u{" as two, so a statement
// cannot disguise itself or forge an escape. Newlines and tabs stay.
func visibleSQL(sql string) string {
	var b strings.Builder
	for i, r := range sql {
		switch {
		case r == '\\' && strings.HasPrefix(sql[i+1:], "u{"):
			b.WriteString(`\\`)
		case r != '\n' && r != '\t' && hidden(r):
			fmt.Fprintf(&b, "\\u{%04X}", r)
		default:
			b.WriteRune(r)
		}
	}
	return b.String()
}

// AgentExecute runs one write or DDL statement for an agent, after the user
// approved it. It refuses at once on a prod or unknown label, shows the whole
// statement on the approval card, reads the connection again when the approval
// arrives (the label may have changed while the user decided), and spends the
// approval, which holds for this statement, connection and session only.
func (s *Service) AgentExecute(ctx context.Context, in *AgentExecuteInput) (AgentResult, error) {
	if in.Approver == nil {
		return AgentResult{}, errcode.New(errcode.FailedPrecondition, "no approval flow is available, so no write is run")
	}
	conn, err := s.agentConnection(ctx, in.WorkspaceID, in.Connection)
	if err != nil {
		return AgentResult{}, err
	}
	st, err := checkWrite(in.SQL, conn.Engine)
	if err != nil {
		return AgentResult{}, err
	}
	if conn.ProdLike() {
		return AgentResult{}, refuse("writes are refused on a connection whose label is not dev, uat or stg")
	}
	if _, roleErr := s.preflightRole(ctx, conn, in.WorkspaceID); roleErr != nil {
		return AgentResult{}, roleErr
	}
	estimate, err := s.estimateRows(ctx, conn, in.WorkspaceID, &st)
	if err != nil {
		return AgentResult{}, err
	}
	digest := AgentDigest(in.SessionID, conn.ID, st.Text)
	card := &AgentCard{
		ConnectionID: conn.ID, ConnectionName: conn.Name, Engine: conn.Engine, Label: conn.EnvLabel, Kind: st.Kind,
		VisibleSQL: visibleSQL(st.Text), EstimatedRows: estimate, SessionID: in.SessionID, WorkspaceID: in.WorkspaceID, Digest: digest,
	}
	token, err := in.Approver.Approve(ctx, card)
	if err != nil {
		return AgentResult{}, fmt.Errorf("approve the write: %w", err)
	}
	return s.runApproved(ctx, in, conn, &st, token)
}

// runApproved runs the statement the user approved, on a connection of its own.
func (s *Service) runApproved(ctx context.Context, in *AgentExecuteInput, was *Connection, st *classify.Statement, token string) (AgentResult, error) {
	c, release, err := s.openAgentConn(ctx, was, in.WorkspaceID)
	if err != nil {
		return AgentResult{}, err
	}
	defer release()
	// The label is read again, after the connection is open and right before the
	// statement: a label that changed while the user was deciding, or any other
	// edit of the connection, voids the approval (TOCTOU).
	now, err := s.agentConnection(ctx, in.WorkspaceID, was.ID)
	if err != nil {
		return AgentResult{}, err
	}
	if now.ProdLike() || now.EnvLabel != was.EnvLabel || !now.UpdatedAt.Equal(was.UpdatedAt) {
		return AgentResult{}, refuse("the connection changed after the approval was asked for; the write was not run")
	}
	if err := in.Approver.Claim(token, AgentDigest(in.SessionID, now.ID, st.Text)); err != nil {
		return AgentResult{}, errcode.New(errcode.DatabaseAgentDenied, "the approval could not be used for this statement")
	}
	return s.runAgentStatement(ctx, now, c, st.Text, false, s.agentLimits())
}

// estimateRows asks the server how many rows an INSERT, UPDATE, DELETE or REPLACE
// would touch, with EXPLAIN and never ANALYZE inside a READ ONLY transaction, on PostgreSQL only. It
// is a guess for the card: any failure is -1.
func (s *Service) estimateRows(ctx context.Context, conn *Connection, workspaceID string, st *classify.Statement) (int64, error) {
	// MySQL and MariaDB evaluate subqueries and stored or sequence functions while
	// they optimise an EXPLAIN, and a READ ONLY transaction refuses EXPLAIN UPDATE
	// there, so no estimate is made before the user has decided: it is unavailable.
	if conn.Engine != EnginePostgres {
		return -1, nil
	}
	switch st.Verb {
	case "INSERT", "UPDATE", "DELETE", "REPLACE", "MERGE":
	default:
		return -1, nil
	}
	c, release, err := s.openAgentConn(ctx, conn, workspaceID)
	if err != nil {
		return -1, err
	}
	defer release()
	// Inside READ ONLY: planning may fold an immutable function, and a function that
	// writes then fails instead of writing. The statement starts with its own verb,
	// so the prefix can only be EXPLAIN with FORMAT JSON, which never executes it.
	res, err := s.runAgentStatement(ctx, conn, c, "EXPLAIN (FORMAT JSON) "+st.Text, true, s.agentLimits())
	if err != nil {
		// A refusal that is about trust or a connection that would not open must
		// stop the write too; any other failure only loses the estimate.
		if errcode.CodeOf(err) == errcode.DatabaseAgentRefused {
			return -1, err
		}
		return -1, nil
	}
	return planRows(conn.Engine, &res), nil
}

// planRows reads the row estimate out of an EXPLAIN result.
func planRows(engine Engine, res *AgentResult) int64 {
	if res.Err != nil || len(res.Rows) == 0 {
		return -1
	}
	if engine == EnginePostgres {
		return pgPlanRows(res.Rows[0])
	}
	return myPlanRows(res)
}

func pgPlanRows(row []*string) int64 {
	if len(row) == 0 || row[0] == nil {
		return -1
	}
	var plans []planNode
	if json.Unmarshal([]byte(*row[0]), &plans) != nil || len(plans) == 0 {
		return -1
	}
	// The top node of a write has no rows of its own; the scan below it holds the
	// estimate, so the largest of the tree is the best guess.
	return int64(plans[0].Plan.maxRows())
}

// myPlanRows takes the largest of the rows column of MySQL's tabular EXPLAIN.
func myPlanRows(res *AgentResult) int64 {
	idx := slices.IndexFunc(res.Columns, func(c AgentColumn) bool { return strings.EqualFold(c.Name, "rows") })
	best := int64(-1)
	for _, row := range res.Rows {
		if idx < 0 || idx >= len(row) || row[idx] == nil {
			continue
		}
		if n, err := strconv.ParseInt(*row[idx], 10, 64); err == nil && n > best {
			best = n
		}
	}
	return best
}

// planNode is one node of PostgreSQL's EXPLAIN (FORMAT JSON), and the root that
// wraps the plan.
type planNode struct {
	Plan  *planNode  `json:"Plan,omitempty"`
	Rows  float64    `json:"Plan Rows"`
	Plans []planNode `json:"Plans"`
}

func (n *planNode) maxRows() float64 {
	if n == nil {
		return -1
	}
	best := n.Rows
	for i := range n.Plans {
		best = max(best, n.Plans[i].maxRows())
	}
	return best
}
