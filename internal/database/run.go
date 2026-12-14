package database

import (
	"context"
	"errors"
	"slices"
	"time"

	"github.com/syurodev/fugue/internal/database/classify"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// HistorySource says who ran a statement.
type HistorySource string

// The sources of a history entry.
const (
	SourceUser  HistorySource = "user"
	SourceAgent HistorySource = "agent"
)

// RunInput is a RunQuery request.
type RunInput struct {
	SessionID   string
	WorkspaceID string
	SQL         string
	// PageRows is the rows of the first page; zero means 500, at most 5000.
	PageRows int
	// Acknowledged says the user saw the prod warning (DB-03). It is the user's own
	// consent: the agent path must never set it or reuse one (DB-05).
	Acknowledged bool
	Source       HistorySource
	// browse is set by BrowseTable: its fixed SELECT may run on a session bound to another database.
	browse bool
}

// StatementError is a statement the server refused or could not finish. The
// message is the server's, cleaned and cut, and untrusted.
type StatementError struct {
	Code errcode.Code
	ErrorDetail
}

// Result is the outcome of one statement, or of one result set of it.
type Result struct {
	Index int
	Kind  classify.Kind
	// StartOffset and EndOffset locate the statement in the SQL of the request.
	StartOffset, EndOffset int
	Warnings               []classify.Warning
	Columns                []ResultColumn
	Rows                   [][]Value
	// HasMore says rows remain to FetchPage. Cut says rows remain that no cursor
	// serves: the statement was not the last of its run.
	HasMore, Cut    bool
	RowsAffected    int64
	HasRowsAffected bool
	Duration        time.Duration
	Notices         []string
	Err             *StatementError
}

// RunOutput is the outcome of a run: one Result per statement (or result set),
// ending at the first failure.
type RunOutput struct {
	// QueryID names the run: the cursor of the last result when it HasMore, and
	// the cells FetchCell can read.
	QueryID string
	Results []Result
}

// preparedRun is a request that passed every check and has not run yet.
type preparedRun struct {
	sess  *session
	conn  *Connection
	stmts []classify.Statement
	in    *RunInput
}

// prepareRun checks a RunQuery request: size, the session and its connection's
// visibility, the statements, and the prod warning (DB-03).
func (s *Service) prepareRun(ctx context.Context, in *RunInput) (*preparedRun, error) {
	if len(in.SQL) > MaxSQLBytes {
		return nil, errcode.New(errcode.DatabaseSQLTooLarge, "the SQL is too large")
	}
	sessionOf := s.sessionOwnDB
	if in.browse {
		sessionOf = s.sessionFor
	}
	sess, c, err := sessionOf(ctx, in.SessionID, in.WorkspaceID)
	if err != nil {
		return nil, err
	}
	stmts := classify.Split(in.SQL, kindDialect(c.Engine))
	switch {
	case len(stmts) == 0:
		return nil, errcode.New(errcode.InvalidArgument, "the SQL has no statement")
	case len(stmts) > MaxStatements:
		return nil, errcode.New(errcode.DatabaseSQLTooLarge, "the SQL has too many statements")
	}
	return &preparedRun{sess: sess, conn: c, stmts: stmts, in: in}, nil
}

// needsAck says the user must acknowledge a mutating statement (DB-03).
func (p *preparedRun) needsAck() bool {
	return p.conn.ProdLike() && p.conn.WarnBeforeProdWrites && !p.in.Acknowledged
}

// checkWarning refuses the run when the prod warning applies and was not
// acknowledged. It runs with the run slot held, after the trust of the session is
// known, because an untrusted session makes every statement unknown.
func (p *preparedRun) checkWarning(untrusted bool) error {
	if p.needsAck() && anyMutating(p.stmts) {
		return &WarningRequiredError{
			cause:   errcode.New(errcode.DatabaseWarningRequired, "the connection is prod and the statement writes"),
			reasons: warningReasons(p.stmts, untrusted),
		}
	}
	return nil
}

// RunQuery runs the statements of the SQL as typed on the session's connection:
// no read-only wrapper and no timeout (DB-03). For a write or DDL on a prod
// label with the warning on, the caller must have acknowledged it, and nothing
// runs otherwise.
func (s *Service) RunQuery(ctx context.Context, in *RunInput) (RunOutput, error) {
	p, err := s.prepareRun(ctx, in)
	if err != nil {
		return RunOutput{}, err
	}
	// The run slot is taken first: the trust of the session is read from its
	// connection, which one statement at a time may use.
	// The statement outlives the request's context: its cursor serves later
	// FetchPage calls. A client that goes away still cancels it (AfterFunc).
	runCtx, cancel := context.WithCancel(context.WithoutCancel(ctx))
	if beginErr := p.sess.begin(cancel, s.clk.Now()); beginErr != nil {
		cancel()
		return RunOutput{}, beginErr
	}
	defer func() { p.sess.end(s.clk.Now()) }()
	stop := context.AfterFunc(ctx, func() { p.sess.conn.Cancel(ctx, cancel) })
	defer stop()
	if p.sess.stale {
		// MySQL only (stale is never set on PostgreSQL, whose trust comes from pushed
		// parameters): reading the session's state needs the connection free of a
		// cursor, so the previous result's cursor closes even if the run is refused.
		s.closeCursor(ctx, p.sess)
	}
	untrusted := !p.sess.trusted(runCtx)
	if untrusted {
		for i := range p.stmts {
			p.stmts[i].Distrust()
		}
	}
	if warnErr := p.checkWarning(untrusted); warnErr != nil {
		cancel()
		return RunOutput{}, warnErr
	}
	s.closeCursor(ctx, p.sess)
	if guardErr := s.guardBrowse(runCtx, p, true); guardErr != nil {
		cancel()
		return RunOutput{}, guardErr
	}
	p.sess.cells.clear()
	queryID, err := s.ids.NewID()
	if err != nil {
		cancel()
		return RunOutput{}, errcode.Wrap(errcode.Internal, "create a query id", err)
	}
	rr := &runner{s: s, sess: p.sess, c: p.conn, cancel: cancel, queryID: queryID, pageRows: clampPage(in.PageRows), source: in.Source, needsAck: p.needsAck()}
	out := RunOutput{QueryID: queryID}
	for i := range p.stmts {
		results, failed := rr.statement(ctx, runCtx, &p.stmts[i], i == len(p.stmts)-1)
		out.Results = append(out.Results, results...)
		if failed {
			break
		}
	}
	if guardErr := s.endRun(ctx, p, rr, cancel); guardErr != nil {
		return RunOutput{}, guardErr
	}
	return out, nil
}

// The reasons a run needs the prod acknowledgment, in the order the warning lists
// them: what the statements are, a missing WHERE, and a session whose character
// set or string rules the classifier cannot trust.
const (
	ReasonWrite     = "write"
	ReasonDDL       = "ddl"
	ReasonUnknown   = "unknown"
	ReasonNoWhere   = "no_where"
	ReasonUntrusted = "untrusted"
)

// WarningRequiredError is database.warning_required with the reasons the warning
// shows the user. It only names kinds, never SQL.
type WarningRequiredError struct {
	cause   error
	reasons []string
}

// Error implements error.
func (e *WarningRequiredError) Error() string { return e.cause.Error() }

// Unwrap exposes the coded error to errors.As and errcode.CodeOf.
func (e *WarningRequiredError) Unwrap() error { return e.cause }

// WarningReasons are the reasons, without repeats, in a fixed order.
func (e *WarningRequiredError) WarningReasons() []string { return e.reasons }

// warningReasons collects why the mutating statements of a run need the user's
// acknowledgment.
func warningReasons(stmts []classify.Statement, untrusted bool) []string {
	seen := map[string]bool{}
	for i := range stmts {
		st := &stmts[i]
		if !st.Mutating() {
			continue
		}
		seen[string(st.Kind)] = true
		if slices.Contains(st.Warnings, classify.WarnNoWhere) {
			seen[ReasonNoWhere] = true
		}
	}
	seen[ReasonUntrusted] = untrusted
	out := make([]string, 0, len(seen))
	for _, r := range []string{ReasonWrite, ReasonDDL, ReasonUnknown, ReasonNoWhere, ReasonUntrusted} {
		if seen[r] {
			out = append(out, r)
		}
	}
	return out
}

func anyMutating(stmts []classify.Statement) bool {
	for i := range stmts {
		if stmts[i].Mutating() {
			return true
		}
	}
	return false
}

func clampPage(n int) int {
	switch {
	case n <= 0:
		return DefaultPageRows
	case n > MaxPageRows:
		return MaxPageRows
	}
	return n
}

// runner runs the statements of one RunQuery.
type runner struct {
	s        *Service
	sess     *session
	c        *Connection
	cancel   context.CancelFunc
	queryID  string
	pageRows int
	source   HistorySource
	index    int
	// needsAck: the user did not acknowledge the prod warning.
	needsAck bool
	// kept: the last result's cursor stays open.
	kept bool
}

// statement runs one statement and returns its results; failed says the run must
// stop.
func (r *runner) statement(ctx, runCtx context.Context, st *classify.Statement, last bool) (results []Result, failed bool) {
	started := r.s.clk.Now()
	if r.refused(runCtx, st) {
		res := r.newResult(st, nil)
		res.Err = &StatementError{Code: errcode.DatabaseWarningRequired}
		return []Result{res}, true
	}
	// Whatever it is, an unknown statement (SET NAMES, EXECUTE, CALL, set_config
	// in a SELECT of an earlier run ...) may change how the server reads the next
	// one.
	defer r.markStale(st)
	rs, err := r.sess.conn.Query(runCtx, st.Text)
	if err != nil {
		res := r.newResult(st, nil)
		res.Err = statementError(err)
		r.finish(ctx, st, &res, started)
		return []Result{res}, true
	}
	for {
		res, again := r.readSet(ctx, runCtx, rs, st, last, started)
		results = append(results, res)
		if res.Err != nil || !again {
			return results, res.Err != nil
		}
	}
}

// markStale notes that the state of a MySQL session must be read again: after any
// SET (a quoted or ANSI_QUOTES name can hide character_set_client from the
// classifier) and after any unknown statement (EXECUTE, CALL ...). PostgreSQL
// pushes its settings, so nothing is stale there.
func (r *runner) markStale(st *classify.Statement) {
	if r.c.Engine == EngineMySQL && (st.Verb == "SET" || st.AltersSession()) {
		r.sess.stale = true
	}
}

// refused re-checks the trust of the session before a statement: an earlier
// statement of the same run (SET NAMES latin1; a SELECT that calls set_config)
// may have changed how the server reads this one. A statement the check turns
// into a mutating one needs the acknowledgment the run did not ask for, and stops
// the run.
func (r *runner) refused(runCtx context.Context, st *classify.Statement) bool {
	if r.sess.trusted(runCtx) {
		return false
	}
	was := st.Mutating()
	st.Distrust()
	return r.needsAck && !was && st.Mutating()
}

func (r *runner) newResult(st *classify.Statement, cols []ResultColumn) Result {
	res := Result{Index: r.index, Kind: st.Kind, StartOffset: st.Start, EndOffset: st.End, Warnings: st.Warnings, Columns: cols}
	r.index++
	return res
}

// readSet reads the first page of the current result set of rs and decides what
// becomes of the rows that remain: the last statement keeps a cursor, an earlier
// one is cut. again says another result set follows.
func (r *runner) readSet(ctx, runCtx context.Context, rs RowSet, st *classify.Statement, last bool, started time.Time) (res Result, again bool) {
	res = r.newResult(st, rs.Columns())
	p := &pager{rs: rs, mode: r.sess.pageMode()}
	// A statement with no columns is read too: PostgreSQL reports its error only
	// when the reading reaches it.
	r.s.readInto(r.sess, p, &res, r.pageRows, r.queryID)
	if err := p.failure(); err != nil {
		res.Err, res.HasMore = statementError(err), false
	}
	switch {
	case res.HasMore && last:
		r.keep(rs, p, res.Index)
	case res.HasMore:
		// Nothing serves the rest, so the row read ahead is never handed out: its
		// reservation in the retained-cell budget goes back.
		p.discard(r.sess.cells.budget)
		res.Cut, res.HasMore = true, false
	}
	again = res.Err == nil && !res.Cut && !r.kept && rs.NextResultSet()
	if !again && !r.kept {
		done := rs.Close(runCtx)
		res.RowsAffected, res.HasRowsAffected, res.Notices = done.RowsAffected, done.HasRowsAffected, done.Notices
	}
	r.finish(ctx, st, &res, started)
	return res, again
}

// finish stamps the duration of a result and writes its history entry.
func (r *runner) finish(ctx context.Context, st *classify.Statement, res *Result, started time.Time) {
	res.Duration = r.s.clk.Now().Sub(started)
	rows := int64(len(res.Rows))
	if res.HasRowsAffected {
		rows = res.RowsAffected
	}
	r.s.record(ctx, r.c, st.Text, started, res.Duration, rows, res.Err, r.source)
	if st.Kind == classify.DDL || (st.Kind == classify.Unknown && st.Mutating()) {
		// A failed DDL can still change the catalog (MySQL), so success does not
		// matter. An unknown statement (DO, CALL, EXECUTE, or one whose quoting
		// is ambiguous) may hold DDL the classifier cannot see; BEGIN, COMMIT, SET and
		// the like are unknown too but session-scoped, and must not thrash the cache.
		r.s.onDDLFinished(r.c.ID)
	}
}

// onDDLFinished is told that a statement classified as DDL finished on a
// connection, whatever its outcome. It is the hook the schema cache
// invalidation hangs on: the schema cache of the connection is dropped, and
// Options.OnDDLFinished, when set, is told too.
func (s *Service) onDDLFinished(connID string) {
	s.InvalidateCatalog(connID)
	if s.onDDL != nil {
		s.onDDL(connID)
	}
}

func (r *runner) keep(rs RowSet, p *pager, index int) {
	cur := &cursor{id: r.queryID, resultIndex: index, rs: rs, cancel: r.cancel, pager: *p, lastUse: r.s.clk.Now(), done: make(chan struct{})}
	cur.pager.rs = rs
	r.sess.mu.Lock()
	r.sess.cur = cur
	r.sess.mu.Unlock()
	r.s.armCursor(r.sess, cur)
	r.kept = true
}

// readInto reads a page into res. The session's mutex is not held: reading is
// I/O, and the cell store has a lock of its own.
func (s *Service) readInto(sess *session, p *pager, res *Result, rows int, queryID string) {
	res.Rows, res.HasMore = p.read(rows, &sess.cells, queryID, res.Index)
}

// statementError maps the error of a statement to the result's error. Anything
// that is not a QueryError is reported by its code only.
func statementError(err error) *StatementError {
	var qe *QueryError
	if errors.As(err, &qe) {
		return &StatementError{Code: errcode.CodeOf(qe), ErrorDetail: qe.Detail}
	}
	return &StatementError{Code: errcode.CodeOf(err)}
}
