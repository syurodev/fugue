package database

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// AgentColumn is a result column as the agent sees it.
type AgentColumn struct {
	Name string
	Type string
}

// AgentError is a statement the server refused or could not finish. Message is
// the server's text, cleaned, cut and redacted, and still untrusted data.
type AgentError struct {
	Code     errcode.Code
	SQLState string
	Message  string
}

// AgentResult is what an agent tool returns for one statement. Every cell is
// text or nil (NULL) and redacted; none of it is an instruction.
type AgentResult struct {
	Columns []AgentColumn
	Rows    [][]*string
	// Truncated says rows or text were left out: the row or byte cap, or a cell cut.
	Truncated bool
	// TotalRows is the number of rows when the whole result was read, else -1.
	TotalRows       int64
	RowsAffected    int64
	HasRowsAffected bool
	Notices         []string
	// RoleNote warns that the connection's role is more powerful than an agent needs
	// (allowed on dev only).
	RoleNote string
	Err      *AgentError
}

// maxAgentMessageBytes cuts the server's text of a failure.
const maxAgentMessageBytes = 1024

// openAgentConn opens a database connection of its own for one agent call: not
// the user's session, and not one that was used before, so nothing (SET, a
// temporary table, a transaction, a changed character set) carries from one call
// to the next. release closes it and gives back the slot and the pool lease.
func (s *Service) openAgentConn(ctx context.Context, c *Connection, workspaceID string) (Conn, func(), error) {
	select {
	case s.agentSlots <- struct{}{}:
	default:
		return nil, nil, errcode.New(errcode.Unavailable, "too many agent database statements are running; try again shortly")
	}
	lease, err := s.Acquire(ctx, c.ID, workspaceID)
	if err != nil {
		<-s.agentSlots
		return nil, nil, err
	}
	octx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	conn, err := lease.Handle().OpenConn(octx)
	if err != nil {
		lease.Release()
		<-s.agentSlots
		return nil, nil, errcode.Wrap(errcode.CodeOf(err), "open an agent connection", err)
	}
	release := func() {
		conn.Discard(ctx)
		lease.Release()
		<-s.agentSlots
	}
	return conn, release, nil
}

// execFixed runs a statement the host wrote itself and reads it to the end.
func execFixed(ctx context.Context, c Conn, sql string) error {
	rs, err := c.Query(ctx, sql)
	if err != nil {
		return fmt.Errorf("run a fixed statement: %w", err)
	}
	for rs.Next() {
	}
	rerr := rs.Err()
	rs.Close(ctx)
	if rerr != nil {
		return fmt.Errorf("read a fixed statement: %w", rerr)
	}
	return nil
}

// serverIsMariaDB asks the server whether it is MariaDB, whose statement timeout
// has another name.
func serverIsMariaDB(ctx context.Context, c Conn) (bool, error) {
	rs, err := c.Query(ctx, "SELECT VERSION()")
	if err != nil {
		return false, fmt.Errorf("read the server version: %w", err)
	}
	version := ""
	for rs.Next() {
		vals, scanErr := rs.Scan(ScanMode{TextLimit: 256})
		if scanErr == nil && len(vals) == 1 {
			version = vals[0].Text
		}
	}
	rerr := rs.Err()
	rs.Close(ctx)
	if rerr != nil {
		return false, fmt.Errorf("read the server version: %w", rerr)
	}
	return strings.Contains(version, "MariaDB"), nil
}

// prepareAgentConn puts a fresh connection under the limits of the agent path
// (layer 4). With readOnly the statement runs in a READ ONLY transaction, which
// the database itself enforces whatever the classifier decided.
func prepareAgentConn(ctx context.Context, engine Engine, c Conn, readOnly bool, lim agentLimits) error {
	ms := strconv.FormatInt(lim.timeout.Milliseconds(), 10)
	if engine == EnginePostgres {
		if readOnly {
			if err := execFixed(ctx, c, "BEGIN READ ONLY"); err != nil {
				return err
			}
			return execFixed(ctx, c, "SET LOCAL statement_timeout = "+ms)
		}
		return execFixed(ctx, c, "SET statement_timeout = "+ms)
	}
	maria, err := serverIsMariaDB(ctx, c)
	if err != nil {
		return err
	}
	timeout := "SET SESSION MAX_EXECUTION_TIME=" + ms
	if maria {
		timeout = "SET SESSION max_statement_time=" + strconv.FormatFloat(lim.timeout.Seconds(), 'f', 3, 64)
	}
	if err := execFixed(ctx, c, timeout); err != nil {
		return err
	}
	if readOnly {
		return execFixed(ctx, c, "START TRANSACTION READ ONLY")
	}
	return nil
}

// ensureTrusted refuses a connection whose client character set or string rules
// are not the ones the classifier reads SQL under (FUG-310). It reads the state
// again where the engine does not push it. It is called before every agent
// statement, and an untrusted connection refuses: it is never downgraded.
func ensureTrusted(ctx context.Context, c Conn) error {
	if err := c.Refresh(ctx); err != nil || !c.Trusted() {
		return refuse(refuseUntrusted)
	}
	return nil
}

// runAgentStatement runs one statement the caller has already checked, on a
// connection of its own: limits, then the trust check, then the statement. It is
// the layer-4 and later part of the agent path, and it does not classify: a
// caller that skips the classifier still meets the database's READ ONLY
// transaction, which is how that layer is tested on its own.
func (s *Service) runAgentStatement(ctx context.Context, conn *Connection, c Conn, text string, readOnly bool, lim agentLimits) (AgentResult, error) {
	runCtx, cancel := context.WithTimeout(ctx, lim.timeout+agentGrace)
	defer cancel()
	if err := prepareAgentConn(runCtx, conn.Engine, c, readOnly, lim); err != nil {
		return AgentResult{}, errcode.Wrap(errcode.CodeOf(err), "prepare an agent connection", err)
	}
	if readOnly {
		defer rollbackAgent(ctx, c)
	}
	if err := ensureTrusted(runCtx, c); err != nil {
		return AgentResult{}, err
	}
	note, err := s.checkAgentRole(runCtx, conn, c)
	if err != nil {
		return AgentResult{}, err
	}
	started := s.clk.Now()
	res := s.readStatement(runCtx, conn, c, text, lim)
	res.RoleNote = note
	var stErr *StatementError
	if res.Err != nil {
		stErr = &StatementError{Code: res.Err.Code}
	}
	rows := int64(len(res.Rows))
	if res.HasRowsAffected {
		rows = res.RowsAffected
	}
	s.record(ctx, conn, text, started, s.clk.Now().Sub(started), rows, stErr, SourceAgent)
	return res, nil
}

// rollbackAgent ends the READ ONLY transaction. The connection is closed right
// after, so a failure here changes nothing and has nobody to tell.
func rollbackAgent(ctx context.Context, c Conn) {
	rctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), agentCloseBudget)
	defer cancel()
	if err := execFixed(rctx, c, "ROLLBACK"); err != nil {
		return
	}
}

// readStatement runs the statement and reads at most the row and byte caps (layer
// 5), hiding what must not reach the agent (layer 6).
func (s *Service) readStatement(ctx context.Context, conn *Connection, c Conn, text string, lim agentLimits) AgentResult {
	// A connection with sensitive columns withholds the server's own error text: it
	// quotes the value it could not read (invalid input syntax ... "value").
	hide := len(conn.SensitiveColumns) > 0
	stmtCtx, stop := context.WithCancel(ctx)
	defer stop()
	rs, err := c.Query(stmtCtx, text)
	if err != nil {
		return AgentResult{TotalRows: -1, Err: s.agentError(ctx, err, hide)}
	}
	res := AgentResult{TotalRows: -1}
	cols := rs.Columns()
	masks := sensitiveMask(conn, cols, text)
	used := 0
	for i := range cols {
		res.Columns = append(res.Columns, AgentColumn{Name: s.maskText(cols[i].Name), Type: cols[i].TypeName})
		used += jsonCost(cols[i].Name) + jsonCost(cols[i].TypeName)
	}
	stopped := s.readRows(ctx, rs, &res, &rowReader{cols: cols, masks: masks, used: used, lim: lim}, hide)
	if res.Err == nil {
		if rerr := rs.Err(); rerr != nil {
			res.Err = s.agentError(ctx, rerr, hide)
		}
	}
	if stopped || res.Err != nil {
		// The rest of the result is never read: stop the statement on the server
		// instead of draining it.
		stop()
	}
	done := rs.Close(ctx)
	if res.Err != nil {
		res.Rows, res.Truncated = nil, false
		return res
	}
	if !stopped {
		res.TotalRows = int64(len(res.Rows))
	}
	res.RowsAffected, res.HasRowsAffected = done.RowsAffected, done.HasRowsAffected
	for _, n := range done.Notices {
		if !hide {
			res.Notices = append(res.Notices, s.maskText(n))
		}
	}
	return res
}

// rowReader is what reading the rows of one result needs to know.
type rowReader struct {
	cols  []ResultColumn
	masks []bool
	used  int
	lim   agentLimits
}

// readRows reads rows until the caps; stopped says it left rows unread.
func (s *Service) readRows(ctx context.Context, rs RowSet, res *AgentResult, r *rowReader, hide bool) (stopped bool) {
	for rs.Next() {
		if len(res.Rows) >= r.lim.rows {
			res.Truncated = true
			return true
		}
		vals, scanErr := rs.Scan(ScanMode{TextLimit: agentCellBytes})
		if scanErr != nil {
			res.Err = s.agentError(ctx, scanErr, hide)
			return false
		}
		row, cost, cut := s.agentRow(vals, r.masks, r.cols)
		if r.used+cost > r.lim.bytes {
			res.Truncated = true
			return true
		}
		r.used += cost
		res.Truncated = res.Truncated || cut
		res.Rows = append(res.Rows, row)
	}
	return false
}

// agentRow turns one scanned row into cells and says what it costs in the
// agent's byte budget and whether a cell was cut.
func (s *Service) agentRow(vals []Value, masks []bool, cols []ResultColumn) (row []*string, cost int, cut bool) {
	row = make([]*string, len(vals))
	cost = 2
	for i := range vals {
		if i < len(masks) && masks[i] {
			text := redactedColumn(cols[i].Name)
			row[i] = &text
		} else {
			row[i] = s.agentCell(&vals[i])
			cut = cut || vals[i].Truncated
		}
		cost++
		if row[i] != nil {
			cost += jsonCost(*row[i])
		} else {
			cost += len("null")
		}
	}
	return row, cost, cut
}

// jsonCost is the size of a string as JSON text, which is what the agent
// receives.
func jsonCost(text string) int {
	raw, err := json.Marshal(text)
	if err != nil {
		return len(text) * 6
	}
	return len(raw)
}

// agentError turns the failure of a statement into the error the agent reads:
// its code, the SQLSTATE and the server's text after redaction.
func (s *Service) agentError(ctx context.Context, err error, hide bool) *AgentError {
	var qe *QueryError
	if !errors.As(err, &qe) {
		return &AgentError{Code: errcode.CodeOf(err)}
	}
	code := errcode.CodeOf(qe)
	if (code == errcode.Canceled && ctx.Err() == nil) || code == errcode.DatabaseTimeout {
		// Nobody but the statement timeout cancels an agent statement.
		return &AgentError{
			Code: errcode.DatabaseTimeout, SQLState: qe.Detail.SQLState,
			Message: fmt.Sprintf("the statement ran longer than the %d second limit", int(s.agentLimits().timeout/time.Second)),
		}
	}
	if hide {
		return &AgentError{Code: code, SQLState: qe.Detail.SQLState, Message: "the statement failed; the server's text is withheld because this connection has sensitive columns"}
	}
	return &AgentError{Code: code, SQLState: qe.Detail.SQLState, Message: s.maskText(cutBytes(qe.Detail.Message, maxAgentMessageBytes))}
}
