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
	entries map[string]*poolEntry
	seq     uint64
}

type poolEntry struct {
	gen        uint64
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
	st := &poolState{entries: make(map[string]*poolEntry)}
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

// closeConn closes the pool of one connection, if any.
func (p *pools) closeConn(id string) {
	p.post(func(_ context.Context, st *poolState) { p.closeEntry(st, id) })
}

func (p *pools) closeAll(st *poolState) {
	for id := range st.entries {
		p.closeEntry(st, id)
	}
}

// closeEntry removes an entry, ends whoever waits for it and closes its pool in
// a task: closing blocks until every connection is returned.
func (p *pools) closeEntry(st *poolState, id string) {
	e, ok := st.entries[id]
	if !ok {
		return
	}
	delete(st.entries, id)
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
	id     string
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
			e, ok := st.entries[l.id]
			if !ok || e.gen != l.gen {
				return
			}
			e.leases--
			if e.leases == 0 {
				l.p.startIdle(st, l.id, e)
			}
		})
	})
}

// Acquire returns a lease on the pool of a connection, opening the pool on
// first use. A lease the caller no longer waits for is released.
func (s *Service) Acquire(ctx context.Context, id, workspaceID string) (*Lease, error) {
	// Every caller is checked, not only the one that opens the pool: an open
	// pool must not serve a workspace that cannot see its connection.
	if _, err := s.requireUnlocked(); err != nil {
		return nil, err
	}
	if _, err := loadVisible(ctx, s.db, id, workspaceID); err != nil {
		return nil, err
	}
	reply := make(chan acquireResult, 1)
	if !s.pools.post(func(actorCtx context.Context, st *poolState) { s.pools.acquire(actorCtx, st, id, workspaceID, reply) }) {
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

func (p *pools) acquire(ctx context.Context, st *poolState, id, workspaceID string, reply chan acquireResult) {
	e, ok := st.entries[id]
	switch {
	case ok && e.handle != nil:
		p.grant(e, id, reply)
	case ok:
		e.waiters = append(e.waiters, reply)
	default:
		st.seq++
		openCtx, cancel := context.WithTimeout(ctx, poolOpenBudget)
		e = &poolEntry{gen: st.seq, waiters: []chan acquireResult{reply}, cancelOpen: cancel}
		st.entries[id] = e
		p.startOpen(openCtx, id, workspaceID, e.gen)
	}
}

// grant gives out one lease on a ready entry and stops its idle timer.
func (p *pools) grant(e *poolEntry, id string, reply chan acquireResult) {
	e.leases++
	if e.stopIdle != nil {
		close(e.stopIdle)
		e.stopIdle = nil
	}
	reply <- acquireResult{lease: &Lease{p: p, id: id, gen: e.gen, handle: e.handle}}
}

func (p *pools) startOpen(ctx context.Context, id, workspaceID string, gen uint64) {
	p.opens.Add(1)
	p.s.goTask("database.pool-open", func(context.Context) error {
		defer p.opens.Done()
		h, spec, release, err := p.s.openPool(ctx, id, workspaceID, func() { p.invalidate(id, gen) })
		// The entry may be gone already (a lock, a save, a delete) or the actor
		// may have exited: then nobody owns the pool and it is closed here.
		if !p.post(func(_ context.Context, st *poolState) { p.finishOpen(st, id, gen, h, spec, release, err) }) && err == nil {
			closeHandle(h, spec, release)
		}
		return nil
	})
}

func (p *pools) finishOpen(st *poolState, id string, gen uint64, h Handle, spec *Spec, release func(), err error) {
	e, ok := st.entries[id]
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
		delete(st.entries, id)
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
		p.grant(e, id, w)
	}
	if e.leases == 0 {
		p.startIdle(st, id, e)
	}
}

// invalidate drops the pool of generation gen after its tunnel failed, so the
// next use forwards a fresh port.
func (p *pools) invalidate(id string, gen uint64) {
	p.post(func(_ context.Context, st *poolState) {
		if e, ok := st.entries[id]; ok && e.gen == gen {
			p.closeEntry(st, id)
		}
	})
}

// startIdle arms the idle timer of an entry with no lease. The task closes the
// pool when the timer fires and no lease came back meanwhile.
func (p *pools) startIdle(_ *poolState, id string, e *poolEntry) {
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
				if cur, ok := st.entries[id]; ok && cur == e && e.leases == 0 && e.stopIdle == stop {
					p.closeEntry(st, id)
				}
			})
		case <-stop:
		case <-ctx.Done():
		}
		return nil
	})
}
