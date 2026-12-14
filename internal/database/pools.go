package database

import (
	"context"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// PoolIdleTimeout is how long a pool with no open session and no lease stays
// open (DB-10).
const PoolIdleTimeout = 10 * time.Minute

// poolOpenBudget bounds opening one pool: every Forward attempt and its backoff
// plus the connect itself.
const poolOpenBudget = forwardAttempts*ConnectTimeout + 2*forwardBackoff + ConnectTimeout

// pools owns every pool as one actor: all state lives in the goroutine of loop
// and is changed only by the functions posted to it. Blocking work (opening a
// pool, closing one) runs in separate supervised tasks that report back.
type pools struct {
	s       *Service
	inbox   chan func(context.Context, *poolState)
	lockReq chan struct{}
	done    chan struct{}
	task    interface{ Stop() }
	// opens and closers count the tasks the actor started, so stop can wait for
	// them once the actor has exited and can start no more.
	opens   sync.WaitGroup
	closers sync.WaitGroup
}

type poolState struct {
	entries map[poolKey]*poolEntry
	seq     uint64
	// tick orders the uses of the pools, so the least recently used one is found
	// without a clock.
	tick uint64
}

// poolKey names one pool: a connection and the database it is bound to. The
// connection's own pool has an empty database; any other is an extra pool
// (FUG-316).
type poolKey struct{ conn, db string }

// MaxExtraPools is the most pools a connection keeps open for databases other
// than its own.
const MaxExtraPools = 4

type poolEntry struct {
	gen uint64
	// lastUse is the tick of the last lease given or returned.
	lastUse    uint64
	handle     Handle // nil while the pool is opening
	spec       *Spec
	release    func()
	leases     int
	waiters    []chan acquireResult
	cancelOpen context.CancelFunc
	stopIdle   chan struct{} // non-nil while the idle timer runs
}

type acquireResult struct {
	lease *Lease
	err   error
}

func newPools(s *Service) *pools {
	p := &pools{
		s: s, inbox: make(chan func(context.Context, *poolState), 64),
		lockReq: make(chan struct{}, 1), done: make(chan struct{}),
	}
	p.task = s.goTask("database.pools", p.loop)
	return p
}

func (p *pools) loop(ctx context.Context) error {
	defer close(p.done)
	st := &poolState{entries: make(map[poolKey]*poolEntry)}
	for {
		select {
		case f := <-p.inbox:
			f(ctx, st)
		case <-p.lockReq:
			p.closeAll(st)
		case <-ctx.Done():
			p.closeAll(st)
			return nil
		}
	}
}

// post hands f to the actor. It reports false when the actor has exited.
func (p *pools) post(f func(context.Context, *poolState)) bool {
	select {
	case p.inbox <- f:
		return true
	case <-p.done:
		return false
	}
}

// lock closes every pool. It only signals, so the vault's lock guard that calls
// it neither blocks nor does I/O.
func (p *pools) lock() {
	select {
	case p.lockReq <- struct{}{}:
	default:
	}
}

// stop ends the actor and waits for every pool to be closed.
func (p *pools) stop() {
	p.task.Stop()
	<-p.done
	p.opens.Wait()
	p.closers.Wait()
}

// closeConn closes every pool of one connection, its own and the extra ones.
func (p *pools) closeConn(id string) {
	p.post(func(_ context.Context, st *poolState) {
		for k := range st.entries {
			if k.conn == id {
				p.closeEntry(st, k)
			}
		}
	})
}

func (p *pools) closeAll(st *poolState) {
	for k := range st.entries {
		p.closeEntry(st, k)
	}
}

// closeEntry removes an entry, ends whoever waits for it and closes its pool in
// a task: closing blocks until every connection is returned.
func (p *pools) closeEntry(st *poolState, k poolKey) {
	e, ok := st.entries[k]
	if !ok {
		return
	}
	delete(st.entries, k)
	if e.stopIdle != nil {
		close(e.stopIdle)
	}
	e.cancelOpen()
	for _, w := range e.waiters {
		w <- acquireResult{err: errcode.New(errcode.Unavailable, "the database connection was closed")}
	}
	if e.handle != nil {
		p.closeAsync(e.handle, e.spec, e.release)
	}
}

func (p *pools) closeAsync(h Handle, spec *Spec, release func()) {
	p.closers.Add(1)
	p.s.goTask("database.pool-close", func(context.Context) error {
		defer p.closers.Done()
		closeHandle(h, spec, release)
		return nil
	})
}

// closeHandle closes a pool, its tunnel forward and zeroes its password.
func closeHandle(h Handle, spec *Spec, release func()) {
	h.Close()
	if release != nil {
		release()
	}
	clear(spec.Password)
}

// Lease is a hold on a pool. While any lease is open the pool is never idle
// (DB-10): a session holds one for as long as its tab is open.
type Lease struct {
	p      *pools
	key    poolKey
	gen    uint64
	handle Handle
	once   sync.Once
}

// Handle returns the pool.
func (l *Lease) Handle() Handle { return l.handle }

// Release gives the lease back; calling it twice is harmless.
func (l *Lease) Release() {
	l.once.Do(func() {
		l.p.post(func(_ context.Context, st *poolState) {
			e, ok := st.entries[l.key]
			if !ok || e.gen != l.gen {
				return
			}
			st.tick++
			e.lastUse = st.tick
			e.leases--
			if e.leases == 0 {
				l.p.startIdle(st, l.key, e)
			}
		})
	})
}

// Acquire returns a lease on the pool of a connection, opening the pool on
// first use. A lease the caller no longer waits for is released.
func (s *Service) Acquire(ctx context.Context, id, workspaceID string) (*Lease, error) {
	return s.acquirePool(ctx, poolKey{conn: id}, workspaceID)
}

func (s *Service) acquirePool(ctx context.Context, key poolKey, workspaceID string) (*Lease, error) {
	// Every caller is checked, not only the one that opens the pool: an open
	// pool must not serve a workspace that cannot see its connection.
	if _, err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	if _, err := loadVisible(ctx, s.db, key.conn, workspaceID); err != nil {
		return nil, err
	}
	reply := make(chan acquireResult, 1)
	if !s.pools.post(func(actorCtx context.Context, st *poolState) { s.pools.acquire(actorCtx, st, key, workspaceID, reply) }) {
		return nil, errcode.New(errcode.Unavailable, "the database service is closed")
	}
	select {
	case r := <-reply:
		return r.lease, r.err
	case <-ctx.Done():
		s.goTask("database.acquire-drain", func(taskCtx context.Context) error {
			select {
			case r := <-reply:
				if r.lease != nil {
					r.lease.Release()
				}
			case <-taskCtx.Done():
			}
			return nil
		})
		return nil, errcode.Wrap(errcode.CodeOf(ctx.Err()), "acquire database pool", ctx.Err())
	}
}

func (p *pools) acquire(ctx context.Context, st *poolState, key poolKey, workspaceID string, reply chan acquireResult) {
	e, ok := st.entries[key]
	switch {
	case ok && e.handle != nil:
		p.grant(st, e, key, reply)
	case ok:
		e.waiters = append(e.waiters, reply)
	default:
		if key.db != "" && !p.makeRoom(st, key.conn) {
			reply <- acquireResult{err: errcode.New(errcode.Unavailable, "too many databases of this connection are open; close a table tab and try again")}
			return
		}
		st.seq++
		openCtx, cancel := context.WithTimeout(ctx, poolOpenBudget)
		e = &poolEntry{gen: st.seq, waiters: []chan acquireResult{reply}, cancelOpen: cancel}
		st.entries[key] = e
		p.startOpen(openCtx, key, workspaceID, e.gen)
	}
}

// makeRoom leaves space for one more extra pool of a connection: below the cap
// it does nothing, at it the least recently used pool with no lease is closed.
// It reports false when every extra pool is in use or still opening.
func (p *pools) makeRoom(st *poolState, conn string) bool {
	extra := 0
	var lru poolKey
	var lruUse uint64
	found := false
	for k, e := range st.entries {
		if k.conn != conn || k.db == "" {
			continue
		}
		extra++
		if e.handle != nil && e.leases == 0 && (!found || e.lastUse < lruUse) {
			lru, lruUse, found = k, e.lastUse, true
		}
	}
	if extra < MaxExtraPools {
		return true
	}
	if !found {
		return false
	}
	p.closeEntry(st, lru)
	return true
}

// grant gives out one lease on a ready entry and stops its idle timer.
func (p *pools) grant(st *poolState, e *poolEntry, key poolKey, reply chan acquireResult) {
	e.leases++
	st.tick++
	e.lastUse = st.tick
	if e.stopIdle != nil {
		close(e.stopIdle)
		e.stopIdle = nil
	}
	reply <- acquireResult{lease: &Lease{p: p, key: key, gen: e.gen, handle: e.handle}}
}

func (p *pools) startOpen(ctx context.Context, key poolKey, workspaceID string, gen uint64) {
	p.opens.Add(1)
	p.s.goTask("database.pool-open", func(context.Context) error {
		defer p.opens.Done()
		h, spec, release, err := p.s.openPool(ctx, key, workspaceID, func() { p.invalidate(key, gen) })
		// The entry may be gone already (a lock, a save, a delete) or the actor
		// may have exited: then nobody owns the pool and it is closed here.
		if !p.post(func(_ context.Context, st *poolState) { p.finishOpen(st, key, gen, h, spec, release, err) }) && err == nil {
			closeHandle(h, spec, release)
		}
		return nil
	})
}

func (p *pools) finishOpen(st *poolState, key poolKey, gen uint64, h Handle, spec *Spec, release func(), err error) {
	e, ok := st.entries[key]
	if !ok || e.gen != gen {
		if err == nil {
			p.closeAsync(h, spec, release)
		}
		return
	}
	if err == nil && p.s.vault.Snapshot().State != "unlocked" {
		// A lock that arrived while the pool opened: the lock request may not
		// have been handled yet, and the pool must not outlive it.
		p.closeAsync(h, spec, release)
		err = errcode.New(errcode.FailedPrecondition, "vault is locked")
	}
	if err != nil {
		delete(st.entries, key)
		e.cancelOpen()
		for _, w := range e.waiters {
			w <- acquireResult{err: err}
		}
		return
	}
	e.handle, e.spec, e.release = h, spec, release
	waiters := e.waiters
	e.waiters = nil
	for _, w := range waiters {
		p.grant(st, e, key, w)
	}
	if e.leases == 0 {
		p.startIdle(st, key, e)
	}
}

// invalidate drops the pool of generation gen after its tunnel failed, so the
// next use forwards a fresh port.
func (p *pools) invalidate(key poolKey, gen uint64) {
	p.post(func(_ context.Context, st *poolState) {
		if e, ok := st.entries[key]; ok && e.gen == gen {
			p.closeEntry(st, key)
		}
	})
}

// startIdle arms the idle timer of an entry with no lease. The task closes the
// pool when the timer fires and no lease came back meanwhile.
func (p *pools) startIdle(_ *poolState, key poolKey, e *poolEntry) {
	if e.stopIdle != nil {
		return
	}
	stop := make(chan struct{})
	e.stopIdle = stop
	timer := p.s.clk.NewTimer(PoolIdleTimeout)
	p.s.goTask("database.pool-idle", func(ctx context.Context) error {
		defer timer.Stop()
		select {
		case <-timer.C():
			p.post(func(_ context.Context, st *poolState) {
				if cur, ok := st.entries[key]; ok && cur == e && e.leases == 0 && e.stopIdle == stop {
					p.closeEntry(st, key)
				}
			})
		case <-stop:
		case <-ctx.Done():
		}
		return nil
	})
}
