package database

import (
	"context"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits of query sessions (DB-11, DB-12) and of what one run may carry.
const (
	// MaxSessionsPerConnection is the most open sessions of one connection.
	MaxSessionsPerConnection = 16
	// SessionIdleTimeout closes a session nobody used.
	SessionIdleTimeout = 30 * time.Minute
	// CursorIdleTimeout closes a cursor nobody fetched from.
	CursorIdleTimeout = 5 * time.Minute
	// DefaultPageRows and MaxPageRows are the rows of a page.
	DefaultPageRows = 500
	MaxPageRows     = 5000
	// MaxPageBytes ends a page early, whatever its row count.
	MaxPageBytes = 16 << 20
	// MaxSQLBytes is the largest SQL of a request.
	MaxSQLBytes = 1 << 20
	// MaxStatements is the most statements of one run.
	MaxStatements = 1000
	// stopWait is how long a closing session waits for a canceled statement
	// before it ends the statement's context.
	stopWait = 30 * time.Second
)

// SessionInfo is an open session.
type SessionInfo struct {
	ID           string
	ConnectionID string
}

// sessionManager owns the open sessions. Its mutex guards the maps only and is
// never held across I/O.
type sessionManager struct {
	mu      sync.Mutex
	byID    map[string]*session
	perConn map[string]int
	// counting is the row counts running on each connection's own connections.
	counting map[string]int
	// stopping refuses new sessions; closed refuses new tasks.
	stopping, closed bool
	// tasks counts the supervised tasks it started, which Close waits for.
	tasks sync.WaitGroup
}

func newSessionManager() *sessionManager {
	return &sessionManager{byID: make(map[string]*session), perConn: make(map[string]int), counting: make(map[string]int)}
}

// reserve counts a session that is being opened against its connection's limit.
func (m *sessionManager) reserve(connID string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.stopping || m.closed {
		return errcode.New(errcode.Unavailable, "the database service is closed")
	}
	if m.perConn[connID] >= MaxSessionsPerConnection {
		return errcode.New(errcode.DatabaseSessionLimit, "the connection has too many open sessions")
	}
	m.perConn[connID]++
	return nil
}

// reserveCount takes one of a connection's MaxCountsPerConnection count slots, or
// refuses at once: a count holds a database connection for as long as it runs, and
// the pool keeps headroom for the connections that cancel a statement (a KILL).
func (m *sessionManager) reserveCount(connID string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.counting[connID] >= MaxCountsPerConnection {
		return errcode.New(errcode.DatabaseSessionBusy, "the connection is already counting rows in its limit of tabs")
	}
	m.counting[connID]++
	return nil
}

func (m *sessionManager) releaseCount(connID string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.counting[connID]--
	if m.counting[connID] <= 0 {
		delete(m.counting, connID)
	}
}

func (m *sessionManager) unreserve(connID string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.perConn[connID]--
	if m.perConn[connID] <= 0 {
		delete(m.perConn, connID)
	}
}

func (m *sessionManager) get(id string) (*session, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	sess, ok := m.byID[id]
	return sess, ok
}

// forConn lists the sessions of a connection.
func (m *sessionManager) forConn(connID string) []*session {
	m.mu.Lock()
	defer m.mu.Unlock()
	var out []*session
	for _, sess := range m.byID {
		if connID == "" || sess.connID == connID {
			out = append(out, sess)
		}
	}
	return out
}

// spawn starts a supervised task Close waits for; false means the manager is
// closed and nothing was started.
func (m *sessionManager) spawn(s *Service, name string, fn func(context.Context)) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return false
	}
	m.tasks.Add(1)
	s.goTask(name, func(ctx context.Context) error {
		defer m.tasks.Done()
		fn(ctx)
		return nil
	})
	return true
}

// session is one tab's dedicated connection.
type session struct {
	id, connID, workspaceID string
	// database is the database a workbench session reads; empty for the connection's own.
	database string
	lease    *Lease
	conn     Conn
	// done is closed when the session is closed.
	done chan struct{}

	mu      sync.Mutex
	running bool
	closing bool
	// cancel ends the statement running now; runDone is closed when it is over.
	cancel  context.CancelFunc
	runDone chan struct{}
	lastUse time.Time
	cur     *cursor
	// count is the row count running on a connection of its own, if any.
	count *countRun
	cells cellStore // has its own lock
	tx    TxState
	// stale: a statement ran that may have changed how the server reads SQL, and
	// the view of the connection has not been refreshed since. Only the holder of
	// the run slot touches it.
	stale bool
	// broken: a session on another database lost its read-only state and is
	// closing; nothing may use it (FUG-316).
	broken bool
}

// trusted says a classification of this session's statements may be believed:
// the client character set is UTF-8 and the string rules are the ones the
// classifier assumes (FUG-310). When it is false the caller must treat every
// statement as unknown (classify.Statement.Distrust), so that it takes the
// confirm path and never counts as a read. The agent tools (FUG-296) call it
// before they believe a Kind, for every statement, with the run slot held (it
// may read the session's state from the server, which needs no cursor open).
func (sess *session) trusted(ctx context.Context) bool {
	if sess.stale {
		if err := sess.conn.Refresh(ctx); err != nil {
			return false
		}
		sess.stale = false
	}
	return sess.conn.Trusted()
}

// begin takes the session's run slot: one statement, fetch or export at a time.
func (sess *session) begin(cancel context.CancelFunc, now time.Time) error {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	switch {
	case sess.closing:
		return errcode.New(errcode.DatabaseSessionNotFound, "the session is closed")
	case sess.running:
		return errcode.New(errcode.DatabaseSessionBusy, "the session is running a statement")
	}
	sess.running, sess.cancel, sess.runDone, sess.lastUse = true, cancel, make(chan struct{}), now
	return nil
}

// end gives the run slot back.
func (sess *session) end(now time.Time) {
	state := sess.conn.TxState()
	sess.mu.Lock()
	defer sess.mu.Unlock()
	sess.tx, sess.lastUse, sess.running, sess.cancel = state, now, false, nil
	close(sess.runDone)
}

// countRun is a row count the session started on a connection of its own.
type countRun struct {
	cancel context.CancelFunc
	conn   Conn
}

// beginCount registers a count; one runs at a time per session.
func (sess *session) beginCount(cancel context.CancelFunc, conn Conn) error {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	switch {
	case sess.closing:
		return errcode.New(errcode.DatabaseSessionNotFound, "the session is closed")
	case sess.count != nil:
		return errcode.New(errcode.DatabaseSessionBusy, "the session is already counting rows")
	}
	sess.count = &countRun{cancel: cancel, conn: conn}
	return nil
}

func (sess *session) endCount() {
	sess.mu.Lock()
	sess.count = nil
	sess.mu.Unlock()
}

// OpenSession opens a session on a connection: one dedicated database connection
// of its own (DB-11).
func (s *Service) OpenSession(ctx context.Context, connID, workspaceID string) (SessionInfo, error) {
	return s.OpenDatabaseSession(ctx, connID, workspaceID, "")
}

// OpenDatabaseSession opens a session on one database of a PostgreSQL
// connection saved with no database: the table workbench reads that database
// through it (FUG-316). An empty database is the connection's own, as for
// OpenSession.
func (s *Service) OpenDatabaseSession(ctx context.Context, connID, workspaceID, database string) (SessionInfo, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return SessionInfo{}, err
	}
	if _, err := loadVisible(ctx, s.db, connID, workspaceID); err != nil {
		return SessionInfo{}, err
	}
	if err := s.sessions.reserve(connID); err != nil {
		return SessionInfo{}, err
	}
	sess, err := s.newSession(ctx, connID, workspaceID, database)
	if err != nil {
		s.sessions.unreserve(connID)
		return SessionInfo{}, err
	}
	s.sessions.mu.Lock()
	s.sessions.byID[sess.id] = sess
	s.sessions.mu.Unlock()
	// A lock that came while the connection opened did not see this session; it
	// must not outlive the lock.
	if _, err := s.requireUnlocked(); err != nil {
		s.closeSession(ctx, sess)
		return SessionInfo{}, err
	}
	if !s.watchSession(sess) {
		s.closeSession(ctx, sess)
		return SessionInfo{}, errcode.New(errcode.Unavailable, "the database service is closed")
	}
	return SessionInfo{ID: sess.id, ConnectionID: connID}, nil
}

func (s *Service) newSession(ctx context.Context, connID, workspaceID, database string) (*session, error) {
	id, err := s.ids.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "create a session id", err)
	}
	// The lease keeps the pool open for as long as the session lives (DB-10).
	conn, err := s.Get(ctx, connID, workspaceID)
	if err != nil {
		return nil, err
	}
	key, err := s.resolveDatabase(ctx, &conn, workspaceID, database)
	if err != nil {
		return nil, err
	}
	lease, err := s.acquirePool(ctx, key, workspaceID)
	if err != nil {
		return nil, err
	}
	octx, cancel := context.WithTimeout(ctx, ConnectTimeout)
	defer cancel()
	dbConn, err := lease.Handle().OpenConn(octx)
	if err != nil {
		lease.Release()
		return nil, errcode.Wrap(errcode.CodeOf(err), "open a session connection", err)
	}
	return &session{
		id: id, connID: connID, database: key.db, workspaceID: workspaceID, lease: lease, conn: dbConn,
		done: make(chan struct{}), lastUse: s.clk.Now(), cells: cellStore{budget: s.retain},
	}, nil
}

// pageMode is how the session's pages are scanned: cut cells are kept for
// FetchCell while the service-wide budget allows.
func (sess *session) pageMode() ScanMode {
	m := PageMode()
	m.Reserve = sess.cells.budget.reserve
	return m
}

// CloseSession closes a session and cancels what it runs. Closing one that is
// gone is not an error: a tab may close twice.
func (s *Service) CloseSession(ctx context.Context, sessionID, workspaceID string) error {
	if _, err := s.requireUnlocked(); err != nil {
		return err
	}
	sess, ok := s.sessions.get(sessionID)
	if !ok || sess.workspaceID != workspaceID {
		return nil
	}
	if _, err := loadVisible(ctx, s.db, sess.connID, workspaceID); err != nil {
		return err
	}
	s.closeSession(ctx, sess)
	return nil
}

// startClose marks the session closing and reports what a running statement
// needs to be stopped. When only is set, the session closes only if only holds,
// decided under the same lock that marks it, so a statement that starts at the
// last moment is never canceled by an idle timer.
func (sess *session) startClose(only func() bool) (running bool, cancel context.CancelFunc, runDone chan struct{}, ok bool) {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	if sess.closing || (only != nil && !only()) {
		return false, nil, nil, false
	}
	sess.closing = true
	return sess.running, sess.cancel, sess.runDone, true
}

// closeSession cancels the running statement, waits for it to end, then drops
// the connection and the lease. It is safe to call twice and from any goroutine
// that is not the one running a statement of the session.
func (s *Service) closeSession(ctx context.Context, sess *session) {
	if running, cancel, runDone, ok := sess.startClose(nil); ok {
		s.finishClose(ctx, sess, running, cancel, runDone)
	}
}

func (s *Service) finishClose(ctx context.Context, sess *session, running bool, cancel context.CancelFunc, runDone chan struct{}) {
	s.sessions.mu.Lock()
	delete(s.sessions.byID, sess.id)
	s.sessions.mu.Unlock()
	s.sessions.unreserve(sess.connID)
	if running {
		sess.conn.Cancel(ctx, cancel)
		s.awaitRun(runDone, cancel)
	}
	sess.mu.Lock()
	count := sess.count
	sess.mu.Unlock()
	if count != nil {
		count.conn.Cancel(ctx, count.cancel)
	}
	s.closeCursor(ctx, sess)
	sess.cells.clear()
	close(sess.done)
	sess.conn.Discard(ctx)
	sess.lease.Release()
}

// closeIfIdle closes a session that has not been used for the idle limit; it
// reports the time left when it is not yet idle.
func (s *Service) closeIfIdle(ctx context.Context, sess *session) (time.Duration, bool) {
	left := SessionIdleTimeout
	idle := func() bool {
		if sess.running {
			return false
		}
		left = sess.lastUse.Add(SessionIdleTimeout).Sub(s.clk.Now())
		return left <= 0
	}
	running, cancel, runDone, ok := sess.startClose(idle)
	if !ok {
		return max(left, time.Millisecond), false
	}
	s.finishClose(ctx, sess, running, cancel, runDone)
	return 0, true
}

// awaitRun waits for a canceled statement; one that does not end in time loses
// its context, which ends it whatever the server does.
func (s *Service) awaitRun(runDone <-chan struct{}, cancel context.CancelFunc) {
	timer := s.clk.NewTimer(stopWait)
	defer timer.Stop()
	select {
	case <-runDone:
	case <-timer.C():
		cancel()
		<-runDone
	}
}

// closeConnSessions closes every session of a connection in the background: a
// save or delete must not wait for statements to end.
func (s *Service) closeConnSessions(connID string) {
	for _, sess := range s.sessions.forConn(connID) {
		s.sessions.spawn(s, "database.session-close", func(ctx context.Context) { s.closeSession(ctx, sess) })
	}
}

// closeAllSessions closes every session in the background; the vault's lock
// guard calls it and must not block.
func (s *Service) closeAllSessions() {
	for _, sess := range s.sessions.forConn("") {
		s.sessions.spawn(s, "database.session-lock", func(ctx context.Context) { s.closeSession(ctx, sess) })
	}
}

// stopSessions closes every session and waits for the tasks of all of them. It
// runs on Close, after which no session can open. The sessions close in tasks, so
// that their I/O has a context of the host's own.
func (s *Service) stopSessions() {
	s.sessions.mu.Lock()
	s.sessions.stopping = true
	s.sessions.mu.Unlock()
	for _, sess := range s.sessions.forConn("") {
		s.sessions.spawn(s, "database.session-stop", func(ctx context.Context) { s.closeSession(ctx, sess) })
	}
	s.sessions.mu.Lock()
	s.sessions.closed = true
	s.sessions.mu.Unlock()
	s.sessions.tasks.Wait()
}

// sessionFor returns the open session of the caller, checking on every call that
// the vault is unlocked, that the session is the caller's workspace's and that
// the connection is still visible there.
func (s *Service) sessionFor(ctx context.Context, sessionID, workspaceID string) (*session, *Connection, error) {
	if _, err := s.requireUnlocked(); err != nil {
		return nil, nil, err
	}
	sess, ok := s.sessions.get(sessionID)
	if !ok || sess.workspaceID != workspaceID {
		return nil, nil, errcode.New(errcode.DatabaseSessionNotFound, "the session does not exist")
	}
	if sess.isBroken() {
		return nil, nil, errReadOnlyLost()
	}
	r, err := loadVisible(ctx, s.db, sess.connID, workspaceID)
	if errcode.CodeOf(err) == errcode.DatabaseNotFound {
		return nil, nil, errcode.New(errcode.DatabaseSessionNotFound, "the session does not exist")
	}
	if err != nil {
		return nil, nil, err
	}
	c, _, err := s.open(&r)
	if err != nil {
		return nil, nil, err
	}
	return sess, &c, nil
}

// watchSession arms the idle timer of a session. The timer exists before the
// session is returned, so a test on the fake clock cannot advance past it.
func (s *Service) watchSession(sess *session) bool {
	timer := s.clk.NewTimer(SessionIdleTimeout)
	started := s.sessions.spawn(s, "database.session-idle", func(ctx context.Context) {
		defer timer.Stop()
		for {
			select {
			case <-timer.C():
				wait, closed := s.closeIfIdle(ctx, sess)
				if closed {
					return
				}
				timer.Reset(wait)
			case <-sess.done:
				return
			case <-ctx.Done():
				return
			}
		}
	})
	if !started {
		timer.Stop()
	}
	return started
}
