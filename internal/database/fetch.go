package database

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// FetchPage reads the next page of the cursor of a query. A cursor that idled
// out, or that a newer run replaced, is cursor_expired.
func (s *Service) FetchPage(ctx context.Context, sessionID, workspaceID, queryID string, pageRows int) (Result, error) {
	sess, _, err := s.sessionFor(ctx, sessionID, workspaceID)
	if err != nil {
		return Result{}, err
	}
	cur, err := sess.cursorFor(queryID)
	if err != nil {
		return Result{}, err
	}
	return s.fetchFrom(ctx, sess, cur, queryID, pageRows)
}

// fetchFrom reads a page of cur. The cursor was looked up before the run slot was
// taken, so a timer or a newer run may have ended it meanwhile: it is checked
// again under the session's lock once the slot is ours.
func (s *Service) fetchFrom(ctx context.Context, sess *session, cur *cursor, queryID string, pageRows int) (Result, error) {
	// Canceling a fetch ends the statement the cursor reads, so the slot carries
	// the cursor's own cancel.
	if err := sess.begin(cur.cancel, s.clk.Now()); err != nil {
		return Result{}, err
	}
	defer func() { sess.end(s.clk.Now()) }()
	sess.mu.Lock()
	current := sess.cur == cur
	sess.mu.Unlock()
	if !current {
		return Result{}, errcode.New(errcode.DatabaseCursorExpired, "the result cursor is closed")
	}
	// A fetch can be canceled like a statement: the rows are still coming from
	// the server's statement.
	stop := context.AfterFunc(ctx, func() { sess.conn.Cancel(ctx, cur.cancel) })
	defer stop()
	res := Result{Index: cur.resultIndex, Columns: cur.rs.Columns()}
	started := s.clk.Now()
	s.readInto(sess, &cur.pager, &res, clampPage(pageRows), queryID)
	if failure := cur.pager.failure(); failure != nil {
		res.Err, res.HasMore = statementError(failure), false
	}
	res.Duration = s.clk.Now().Sub(started)
	sess.mu.Lock()
	cur.lastUse = s.clk.Now()
	sess.mu.Unlock()
	if !res.HasMore {
		done := cur.rs.Close(context.WithoutCancel(ctx))
		res.Notices = done.Notices
		s.finishCursor(sess, cur)
	}
	return res, nil
}

// finishCursor drops a cursor that has been read to its end.
func (s *Service) finishCursor(sess *session, cur *cursor) {
	sess.mu.Lock()
	if sess.cur == cur {
		sess.cur = nil
	}
	sess.mu.Unlock()
	cur.cancel()
	cur.end()
}

// Cell is the full value of a cell a page cut.
type Cell struct {
	Kind ValueKind
	// Data is the text or the bytes, at most 16 MiB.
	Data []byte
	// Length is the cell's length on the server; Truncated says Data is shorter.
	Length    int64
	Truncated bool
}

// FetchCell returns a cell a page cut, up to 16 MiB. Only cells of the latest run
// and only while the session keeps them (MaxRetainedBytes) can be read; any
// other is cursor_expired.
func (s *Service) FetchCell(ctx context.Context, sessionID, workspaceID, queryID string, result int, row int64, col int) (Cell, error) {
	sess, _, err := s.sessionFor(ctx, sessionID, workspaceID)
	if err != nil {
		return Cell{}, err
	}
	e, ok := sess.cells.get(cellKey{queryID, result, row, col})
	if !ok {
		return Cell{}, errcode.New(errcode.DatabaseCursorExpired, "the cell is no longer available")
	}
	return Cell{Kind: e.kind, Data: append([]byte(nil), e.data...), Length: e.length, Truncated: e.truncated}, nil
}

// CancelQuery stops the statement the session is running and reports whether
// there was one. It takes no run slot: it is the way to reach a busy session.
func (s *Service) CancelQuery(ctx context.Context, sessionID, workspaceID string) (bool, error) {
	sess, _, err := s.sessionFor(ctx, sessionID, workspaceID)
	if err != nil {
		return false, err
	}
	sess.mu.Lock()
	running, cancel := sess.running, sess.cancel
	sess.mu.Unlock()
	if !running {
		return false, nil
	}
	sess.conn.Cancel(ctx, cancel)
	return true, nil
}

// TxInfo is the transaction state of a session.
type TxInfo struct {
	Open, Failed bool
	// Running says a statement runs now; the state is then the one after the
	// previous statement.
	Running bool
}

// TransactionState reports whether the session has an open transaction.
func (s *Service) TransactionState(ctx context.Context, sessionID, workspaceID string) (TxInfo, error) {
	sess, _, err := s.sessionFor(ctx, sessionID, workspaceID)
	if err != nil {
		return TxInfo{}, err
	}
	sess.mu.Lock()
	defer sess.mu.Unlock()
	return TxInfo{Open: sess.tx.Open, Failed: sess.tx.Failed, Running: sess.running}, nil
}

// Commit commits the session's open transaction.
func (s *Service) Commit(ctx context.Context, sessionID, workspaceID string) (TxInfo, error) {
	return s.endTx(ctx, sessionID, workspaceID, "COMMIT")
}

// Rollback rolls the session's open transaction back.
func (s *Service) Rollback(ctx context.Context, sessionID, workspaceID string) (TxInfo, error) {
	return s.endTx(ctx, sessionID, workspaceID, "ROLLBACK")
}

func (s *Service) endTx(ctx context.Context, sessionID, workspaceID, verb string) (TxInfo, error) {
	sess, _, err := s.sessionOwnDB(ctx, sessionID, workspaceID)
	if err != nil {
		return TxInfo{}, err
	}
	runCtx, cancel := context.WithCancel(context.WithoutCancel(ctx))
	defer cancel()
	if beginErr := sess.begin(cancel, s.clk.Now()); beginErr != nil {
		return TxInfo{}, beginErr
	}
	defer func() { sess.end(s.clk.Now()) }()
	s.closeCursor(ctx, sess)
	rs, err := sess.conn.Query(runCtx, verb)
	if err != nil {
		return TxInfo{}, errcode.Wrap(errcode.CodeOf(err), "end the transaction", err)
	}
	rs.Close(runCtx)
	state := sess.conn.TxState()
	return TxInfo{Open: state.Open, Failed: state.Failed}, nil
}
