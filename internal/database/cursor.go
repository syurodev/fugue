package database

import (
	"context"
	"fmt"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// MaxRetainedBytes is how much of cut cells a session keeps for FetchCell.
const MaxRetainedBytes = 64 << 20

// cursor is the open reading of the last result of a session's run.
type cursor struct {
	id          string
	resultIndex int
	rs          RowSet
	cancel      context.CancelFunc
	pager       pager
	lastUse     time.Time
	done        chan struct{}
	// endOnce makes the close of done idempotent: the idle timer, a finished
	// fetch and a session close can race to end the same cursor.
	endOnce sync.Once
}

// pager reads pages from a RowSet. It holds the row read ahead to learn whether
// more follow, so HasMore is exact.
type pager struct {
	rs      RowSet
	mode    ScanMode
	pending []Value
	hasRow  bool
	next    int64 // ordinal of the next row handed out
	done    bool
	err     error
}

// read returns up to limit rows and whether more follow. It stops early when the
// page holds MaxPageBytes. Cut cells are kept in store under (queryID, result).
func (p *pager) read(limit int, store *cellStore, queryID string, result int) ([][]Value, bool) {
	rows := make([][]Value, 0, min(limit, 64))
	size := 0
	for len(rows) < limit && size < MaxPageBytes {
		vals, ok := p.take()
		if !ok {
			break
		}
		for col := range vals {
			store.keep(cellKey{queryID, result, p.next, col}, &vals[col])
			size += len(vals[col].Text) + 16
		}
		p.next++
		rows = append(rows, vals)
	}
	if p.done {
		return rows, false
	}
	// Read one ahead.
	if p.pending, p.hasRow = p.scanNext(); !p.hasRow {
		p.done = true
	}
	return rows, p.hasRow
}

func (p *pager) take() ([]Value, bool) {
	if p.hasRow {
		p.hasRow = false
		return p.pending, true
	}
	if p.done {
		return nil, false
	}
	vals, ok := p.scanNext()
	if !ok {
		p.done = true
	}
	return vals, ok
}

func (p *pager) scanNext() ([]Value, bool) {
	if !p.rs.Next() {
		return nil, false
	}
	vals, err := p.rs.Scan(p.mode)
	if err != nil {
		p.err, p.done = fmt.Errorf("scan a row: %w", err), true
		return nil, false
	}
	return vals, true
}

// failure is the error that ended the reading.
func (p *pager) failure() error {
	if p.err != nil {
		return p.err
	}
	if err := p.rs.Err(); err != nil {
		return fmt.Errorf("read the rows: %w", err)
	}
	return nil
}

type cellKey struct {
	query  string
	result int
	row    int64
	col    int
}

type cellEntry struct {
	kind      ValueKind
	data      []byte
	length    int64
	truncated bool
}

// cellStore keeps the full value of cells a page had to cut, for FetchCell,
// under a byte limit: the oldest go first.
type cellStore struct {
	mu     sync.Mutex
	budget *byteBudget
	cells  map[cellKey]cellEntry
	order  []cellKey
	bytes  int
}

func (c *cellStore) keep(k cellKey, v *Value) {
	if v.full == nil {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.cells == nil {
		c.cells = make(map[cellKey]cellEntry)
	}
	c.cells[k] = cellEntry{kind: v.Kind, data: v.full, length: v.Len, truncated: int64(len(v.full)) < v.Len}
	c.order = append(c.order, k)
	c.bytes += len(v.full)
	for c.bytes > MaxRetainedBytes && len(c.order) > 0 {
		old := c.order[0]
		c.order = c.order[1:]
		c.dropLocked(old)
	}
	v.full = nil // a page never carries it
}

func (c *cellStore) get(k cellKey) (cellEntry, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.cells[k]
	return e, ok
}

func (c *cellStore) clear() {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.budget != nil {
		c.budget.release(c.bytes)
	}
	c.cells, c.order, c.bytes = nil, nil, 0
}

// dropLocked removes one entry and gives its bytes back; the caller holds mu.
func (c *cellStore) dropLocked(k cellKey) {
	n := len(c.cells[k].data)
	c.bytes -= n
	if c.budget != nil {
		c.budget.release(n)
	}
	delete(c.cells, k)
}

// discard gives back what a row read ahead and never handed out had reserved.
func (p *pager) discard(b *byteBudget) {
	if p.hasRow && b != nil {
		for i := range p.pending {
			b.release(len(p.pending[i].full))
		}
	}
	p.pending, p.hasRow = nil, false
}

// armCursor arms the idle timer of a cursor; it exists before the run returns.
func (s *Service) armCursor(sess *session, cur *cursor) {
	timer := s.clk.NewTimer(CursorIdleTimeout)
	started := s.sessions.spawn(s, "database.cursor-idle", func(ctx context.Context) {
		defer timer.Stop()
		for {
			select {
			case <-timer.C():
				wait, expired := cursorIdleLeft(sess, cur, s.clk.Now())
				if expired {
					s.expireCursor(ctx, sess, cur)
					return
				}
				timer.Reset(wait)
			case <-cur.done:
				return
			case <-ctx.Done():
				return
			}
		}
	})
	if !started {
		timer.Stop()
	}
}

func cursorIdleLeft(sess *session, cur *cursor, now time.Time) (time.Duration, bool) {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	if sess.running {
		return CursorIdleTimeout, false
	}
	left := cur.lastUse.Add(CursorIdleTimeout).Sub(now)
	return max(left, time.Millisecond), left <= 0
}

// expireCursor closes a cursor nobody fetched from, if it is still the one the
// session holds and the session is not busy.
func (s *Service) expireCursor(ctx context.Context, sess *session, cur *cursor) {
	if err := sess.begin(func() {}, s.clk.Now()); err != nil {
		return
	}
	defer func() { sess.end(s.clk.Now()) }()
	sess.mu.Lock()
	same := sess.cur == cur
	sess.mu.Unlock()
	if same {
		s.closeCursor(ctx, sess)
		sess.cells.clear()
	}
}

// closeCursor ends the session's cursor, if any. The caller holds the session's
// run slot or the session is closing. A statement still streaming rows is
// canceled so the close does not wait for the rest, except where cancelling
// would abort the user's transaction.
func (s *Service) closeCursor(ctx context.Context, sess *session) {
	sess.mu.Lock()
	cur := sess.cur
	sess.cur = nil
	sess.mu.Unlock()
	if cur == nil {
		return
	}
	if !cur.pager.done && (!sess.conn.AbortsTxOnCancel() || !sess.conn.TxState().Open) {
		sess.conn.Cancel(ctx, cur.cancel)
	}
	cur.rs.Close(ctx)
	cur.pager.discard(sess.cells.budget)
	cur.cancel()
	cur.end()
}

// end signals the cursor's timer task; it is safe to call more than once.
func (cur *cursor) end() { cur.endOnce.Do(func() { close(cur.done) }) }

// cursorFor returns the session's cursor for queryID or the error of a cursor
// that is gone.
func (sess *session) cursorFor(queryID string) (*cursor, error) {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	if sess.cur == nil || sess.cur.id != queryID {
		return nil, errcode.New(errcode.DatabaseCursorExpired, "the result cursor is closed")
	}
	return sess.cur, nil
}
