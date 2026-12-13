package database

import (
	"strings"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits of the agent database tools (database.mdx §9, §14).
const (
	// AgentMaxRows and AgentMaxBytes end the reading of a result: at most 200 rows
	// and 32 KiB of cell text, as the agent will see it.
	AgentMaxRows  = 200
	AgentMaxBytes = 32 * 1024
	// AgentStatementTimeout bounds one statement on the server.
	AgentStatementTimeout = 30 * time.Second
	// MaxAgentSQLBytes is the largest statement an agent may send.
	MaxAgentSQLBytes = 64 * 1024
	// AgentMaxConcurrent is the most agent statements running at once on the host:
	// every one holds a database connection of its own.
	AgentMaxConcurrent = 8
	// agentCellBytes cuts one cell.
	agentCellBytes = 4 * 1024
	// agentCloseBudget bounds the rollback and the close of an agent connection.
	agentCloseBudget = 10 * time.Second
	// agentGrace is how long past the server's timeout the host waits before it
	// stops waiting itself.
	agentGrace = 10 * time.Second
)

// agentLimits are the limits of one call. Tests lower them; production uses the
// constants.
type agentLimits struct {
	timeout time.Duration
	rows    int
	bytes   int
}

func (s *Service) agentLimits() agentLimits {
	lim := s.agentCfg
	if lim.timeout <= 0 {
		lim.timeout = AgentStatementTimeout
	}
	if lim.rows <= 0 {
		lim.rows = AgentMaxRows
	}
	if lim.bytes <= 0 {
		lim.bytes = AgentMaxBytes
	}
	return lim
}

// refuse is the error of a call the agent layers stop. The text is fixed; it
// never repeats the SQL or a value.
func refuse(text string) error {
	return errcode.New(errcode.DatabaseAgentRefused, text)
}

const (
	refuseUntrusted = "the connection's character set or string rules are not ones Fugue can read SQL under, so no statement is run"
	refuseNotOne    = "exactly one statement is allowed"
)

// readVerbs are the statements fugue_db_query may run (layer 2).
func readVerb(v string) bool {
	switch v {
	case "SELECT", "WITH", "TABLE", "VALUES", "SHOW", "DESCRIBE", "DESC":
		return true
	}
	return false
}

// explainVerb: the statements EXPLAIN is built for. SHOW and DESCRIBE are not
// explainable.
func explainVerb(v string) bool {
	switch v {
	case "SELECT", "WITH", "TABLE", "VALUES":
		return true
	}
	return false
}

// splitOne applies layer 1 and the checks every agent statement passes: valid
// text, one statement, and one the classifier could prove (never unknown or bad).
func splitOne(sql string, engine Engine) (classify.Statement, error) {
	if len(sql) > MaxAgentSQLBytes {
		return classify.Statement{}, refuse("the statement is too large")
	}
	if !utf8.ValidString(sql) || strings.ContainsRune(sql, 0) {
		return classify.Statement{}, refuse("the statement is not valid text")
	}
	stmts := classify.Split(sql, kindDialect(engine))
	if len(stmts) != 1 {
		return classify.Statement{}, refuse(refuseNotOne)
	}
	st := stmts[0]
	if st.Kind == classify.Unknown {
		return classify.Statement{}, refuse("the statement could not be classified, so it is refused (SET, PREPARE, EXECUTE, CALL, DO and the like are never run)")
	}
	return st, nil
}

// denied applies layer 3.
func denied(st *classify.Statement, engine Engine) error {
	if name := classify.Denied(st.Text, kindDialect(engine)); name != "" {
		return refuse("the statement uses " + name + ", which the agent tools never allow")
	}
	return nil
}

// checkRead applies layers 1 to 3 to a statement of fugue_db_query: one
// statement, the read-kind allowlist and the denylist.
func checkRead(sql string, engine Engine) (classify.Statement, error) {
	st, err := splitOne(sql, engine)
	if err != nil {
		return st, err
	}
	if st.Kind != classify.Read || !readVerb(st.Verb) {
		return st, refuse("only a read statement (SELECT, WITH, TABLE, VALUES, SHOW, DESCRIBE) is allowed here; use fugue_db_execute for a write")
	}
	return st, denied(&st, engine)
}

// checkExplain applies the same layers to the statement of fugue_db_explain, and
// refuses what the host's EXPLAIN prefix must not be given: a statement that
// opens with a parenthesis or starts with ANALYZE, or one EXPLAIN cannot take.
func checkExplain(sql string, engine Engine) (classify.Statement, error) {
	st, err := checkRead(sql, engine)
	if err != nil {
		return st, err
	}
	if st.Parenthesized || !explainVerb(st.Verb) {
		return st, refuse("the statement cannot be explained here; give a plain SELECT, WITH, TABLE or VALUES statement without options")
	}
	return st, nil
}

// checkWrite applies layers 1 to 3 to a statement of fugue_db_execute: one
// write or DDL statement. Reads go to fugue_db_query, and COPY, LOAD and IMPORT
// reach the server's files or programs, so no approval can make them safe to
// show in one card.
func checkWrite(sql string, engine Engine) (classify.Statement, error) {
	st, err := splitOne(sql, engine)
	if err != nil {
		return st, err
	}
	if st.Kind != classify.Write && st.Kind != classify.DDL {
		return st, refuse("only a write or DDL statement is run here; use fugue_db_query to read")
	}
	switch st.Verb {
	case "COPY", "LOAD", "IMPORT":
		return st, refuse(st.Verb + " is never run by the agent tools")
	}
	return st, denied(&st, engine)
}
