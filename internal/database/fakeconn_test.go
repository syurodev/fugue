package database

import (
	"context"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// fakeScript is what a statement does on a fakeConn.
type fakeScript struct {
	cols []Column
	rows [][]Value
	err  error
	// sets are further result sets after the first.
	sets []fakeScript
	// block holds the statement until it is closed or its context ends.
	block chan struct{}
	// started is told when the statement has begun.
	started chan struct{}
	done    Done
	// hook runs when the statement starts.
	hook func()
}

// fakeConn is a Conn that answers from a script keyed by the SQL text.
type fakeConn struct {
	mu        sync.Mutex
	scripts   map[string]fakeScript
	queries   []string
	cancels   int
	tx        TxState
	discarded chan struct{}
	once      sync.Once
	abortsTx  bool
}

func newFakeConn() *fakeConn {
	return &fakeConn{scripts: map[string]fakeScript{}, discarded: make(chan struct{})}
}

func (c *fakeConn) script(sql string, s *fakeScript) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.scripts[sql] = *s
}

func (c *fakeConn) Query(ctx context.Context, sql string) (RowSet, error) {
	c.mu.Lock()
	c.queries = append(c.queries, sql)
	s, ok := c.scripts[sql]
	c.mu.Unlock()
	if !ok {
		s = fakeScript{cols: []Column{{Name: "x", TypeName: "int4"}}, rows: [][]Value{{{Kind: KindInt, Int: 1}}}}
	}
	if s.hook != nil {
		s.hook()
	}
	if s.started != nil {
		s.started <- struct{}{}
	}
	if s.block != nil {
		select {
		case <-s.block:
		case <-ctx.Done():
			return nil, newQueryError(errcode.Canceled, "57014", "canceling statement", 0, &Spec{})
		}
	}
	if s.err != nil {
		return nil, s.err
	}
	return &fakeRows{s: s, pos: -1}, nil
}

func (c *fakeConn) Cancel(_ context.Context, cancel context.CancelFunc) {
	c.mu.Lock()
	c.cancels++
	c.mu.Unlock()
	cancel()
}

func (c *fakeConn) AbortsTxOnCancel() bool { return c.abortsTx }

func (c *fakeConn) TxState() TxState {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.tx
}

func (c *fakeConn) Discard(context.Context) { c.once.Do(func() { close(c.discarded) }) }

func (c *fakeConn) executed() []string {
	c.mu.Lock()
	defer c.mu.Unlock()
	return append([]string(nil), c.queries...)
}

type fakeRows struct {
	s      fakeScript
	pos    int
	closed bool
}

func (r *fakeRows) Columns() []Column { return r.s.cols }
func (r *fakeRows) Next() bool {
	r.pos++
	return r.pos < len(r.s.rows)
}

func (r *fakeRows) Scan(ScanMode) ([]Value, error) {
	return append([]Value(nil), r.s.rows[r.pos]...), nil
}

func (r *fakeRows) NextResultSet() bool {
	if len(r.s.sets) == 0 {
		return false
	}
	r.s, r.pos = r.s.sets[0], -1
	return true
}

func (r *fakeRows) Err() error { return r.s.err }

func (r *fakeRows) Close(context.Context) Done {
	r.closed = true
	return r.s.done
}
