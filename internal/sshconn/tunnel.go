package sshconn

import (
	"context"
	"errors"
	"sync"
	"sync/atomic"
	"time"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

const keepaliveRequest = "keepalive@openssh.com"

// errHubClosed tells Forward to start over with a fresh actor: the one it
// found is shutting down.
var errHubClosed = errcode.New(errcode.Unavailable, "the ssh tunnel is closing")

// Forward opens a local port on 127.0.0.1 that forwards to remoteHost:remotePort
// through the SSH client of configuration configID (ssh.mdx §4). Every forward
// of a configuration shares one client. release closes the forward; when the
// last one is released the client closes after IdleTimeout, and a vault lock
// closes it at once (SSH-10). The caller must call release exactly when done;
// calling it twice is harmless.
func (s *Service) Forward(ctx context.Context, configID, workspaceID, remoteHost string, remotePort int) (localAddr string, release func(), err error) {
	if err := ValidateHost(remoteHost); err != nil {
		return "", nil, err
	}
	if err := ValidatePort(remotePort); err != nil {
		return "", nil, err
	}
	if _, err := s.requireUnlocked(); err != nil {
		return "", nil, err
	}
	// The caller's workspace decides which configurations it may use; a
	// workspace configuration of another workspace is not found.
	if _, err := loadVisible(ctx, s.db, configID, workspaceID); err != nil {
		return "", nil, err
	}
	for range 3 {
		h, err := s.tunnels.hubFor(configID)
		if err != nil {
			return "", nil, err
		}
		addr, rel, err := h.acquire(ctx, remoteHost, remotePort)
		if errors.Is(err, errHubClosed) {
			continue
		}
		return addr, rel, err
	}
	return "", nil, errHubClosed
}

// manager owns one actor (hub) per configuration with an open client.
type manager struct {
	s      *Service
	mu     sync.Mutex
	hubs   map[string]*hub
	closed bool
	// dying holds the actors that left hubs but are still shutting down (a
	// connect attempt in flight can take a while to end): wait must outlast them.
	dying []*hub
}

func newManager(s *Service) *manager { return &manager{s: s, hubs: make(map[string]*hub)} }

func (m *manager) hubFor(id string) (*hub, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return nil, errcode.New(errcode.Unavailable, "the ssh service is closed")
	}
	if h, ok := m.hubs[id]; ok {
		return h, nil
	}
	h := &hub{
		m: m, id: id, reqs: make(chan *acquireReq), rels: make(chan *forward), abandon: make(chan struct{}), done: make(chan struct{}),
		connCh: make(chan connResult), deadCh: make(chan uint64), kaCh: make(chan kaResult),
		kept: make(map[string][]byte),
	}
	h.task = m.s.goTask("sshconn.tunnel", h.run)
	m.hubs[id] = h
	return h, nil
}

func (m *manager) remove(h *hub) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.hubs[h.id] == h {
		delete(m.hubs, h.id)
		live := make([]*hub, 0, len(m.dying)+1)
		for _, d := range m.dying {
			select {
			case <-d.task.Done():
			default:
				live = append(live, d)
			}
		}
		live = append(live, h)
		m.dying = live
	}
}

// stopAll asks every actor to close its client. It only cancels, so a vault
// lock guard may call it.
func (m *manager) stopAll() {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, h := range m.hubs {
		h.task.Stop()
	}
}

// stopUsing stops every actor whose client is made from configuration id: its
// own, and those of configurations that reach their server through it. Like
// stopAll it only cancels.
func (m *manager) stopUsing(id string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, h := range m.hubs {
		if h.uses(id) {
			h.task.Stop()
		}
	}
}

// wait blocks until every actor has finished, after closing the manager to new
// forwards.
func (m *manager) wait() {
	m.mu.Lock()
	m.closed = true
	hubs := make([]*hub, 0, len(m.hubs)+len(m.dying))
	for _, h := range m.hubs {
		hubs = append(hubs, h)
	}
	hubs = append(hubs, m.dying...)
	m.mu.Unlock()
	for _, h := range hubs {
		h.task.Stop()
		<-h.task.Done()
	}
}

type acquireReq struct {
	host  string
	port  int
	reply chan acquireRes
	// state is 0 while the caller waits, 1 once the actor took the request and
	// 2 when the caller gave up first; whoever moves it first wins.
	state atomic.Int32
}

type acquireRes struct {
	addr string
	fwd  *forward
	err  error
}

type connResult struct {
	ch  *chain
	err error
}

type kaResult struct {
	gen uint64
	err error
}

// hub is the actor of one configuration. Its goroutine alone owns the client's
// lifecycle: connecting, keepalive, idle, closing. Other goroutines only send it
// messages or read the current client under mu.
type hub struct {
	m    *manager
	id   string
	task *supervise.Task

	reqs chan *acquireReq
	rels chan *forward
	// abandon tells the actor a caller gave up waiting for its forward.
	abandon chan struct{}
	done    chan struct{}
	connCh  chan connResult
	deadCh  chan uint64
	kaCh    chan kaResult

	mu     sync.Mutex // guards client and chainIDs
	client *ssh.Client
	// chainIDs are the configurations the live client was made through (its
	// jump), recorded when it connects.
	chainIDs []string

	channels atomic.Int32
	wg       sync.WaitGroup // child tasks; Added by the actor only
	kept     map[string][]byte
}

// hubState is the actor's private state.
type hubState struct {
	fwds       map[*forward]struct{}
	pending    []*acquireReq
	chain      *chain
	gen        uint64
	connecting bool
	// reconnected is set when the actor reconnects after a drop, so a server
	// that accepts and drops every time is not chased forever. A new acquire,
	// or a client that survives a keepalive interval, clears it.
	reconnected bool
	// cancelConnect ends the connection being made.
	cancelConnect context.CancelFunc
	started       bool
	idleStop      func() bool
	idleC         <-chan time.Time
	kaStop        func() bool
	kaC           <-chan time.Time
	outstand      bool
	misses        int
}

func (h *hub) currentClient() *ssh.Client {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.client
}

func (h *hub) acquire(ctx context.Context, host string, port int) (string, func(), error) {
	req := &acquireReq{host: host, port: port, reply: make(chan acquireRes, 1)}
	select {
	case h.reqs <- req:
	case <-h.done:
		return "", nil, errHubClosed
	case <-ctx.Done():
		return "", nil, errcode.Wrap(errcode.CodeOf(ctx.Err()), "forward canceled", ctx.Err())
	}
	select {
	case r := <-req.reply:
		return h.result(r)
	case <-ctx.Done():
		if req.state.CompareAndSwap(0, 2) {
			select {
			case h.abandon <- struct{}{}:
			case <-h.done:
			}
			return "", nil, errcode.Wrap(errcode.CodeOf(ctx.Err()), "forward canceled", ctx.Err())
		}
		// The actor already took the request: its answer is on the way.
		return h.result(<-req.reply)
	}
}

func (h *hub) result(r acquireRes) (string, func(), error) {
	if r.err != nil {
		return "", nil, r.err
	}
	return r.addr, func() { h.release(r.fwd) }, nil
}

func (h *hub) release(f *forward) {
	f.close()
	select {
	case h.rels <- f:
	case <-h.done:
	}
}

// run is the actor loop.
func (h *hub) run(ctx context.Context) error {
	st := &hubState{fwds: make(map[*forward]struct{})}
	defer h.shutdown(st)
	for {
		if st.finished() {
			return nil
		}
		select {
		case <-ctx.Done():
			return nil
		case req := <-h.reqs:
			st.started = true
			h.onAcquire(ctx, st, req)
		case f := <-h.rels:
			delete(st.fwds, f)
			h.armIdle(st)
		case <-h.abandon:
			h.onAbandon(st)
		case res := <-h.connCh:
			h.onConnected(ctx, st, res)
		case gen := <-h.deadCh:
			h.onClientEnded(ctx, st, gen)
		case r := <-h.kaCh:
			h.onKeepaliveResult(ctx, st, r)
		case <-st.kaC:
			h.onKeepaliveTick(ctx, st)
		case <-st.idleC:
			return nil
		}
	}
}

// finished reports that the actor has nothing left to serve: it has been used,
// and no client, connection attempt, forward or waiting caller remains.
func (st *hubState) finished() bool {
	return st.started && !st.connecting && st.chain == nil && len(st.fwds) == 0 && len(st.pending) == 0
}

func (h *hub) onClientEnded(ctx context.Context, st *hubState, gen uint64) {
	if gen == st.gen && st.chain != nil {
		h.onDead(ctx, st)
	}
}

func (h *hub) onAcquire(ctx context.Context, st *hubState, req *acquireReq) {
	if ctx.Err() != nil {
		// The actor is being stopped; Forward retries on a fresh one.
		h.reply(req, acquireRes{err: errHubClosed})
		return
	}
	st.reconnected = false
	if len(st.fwds)+len(st.pending) >= MaxForwards {
		h.reply(req, acquireRes{err: errcode.New(errcode.SSHForwardLimit, "the configuration already has the maximum number of open forwards")})
		return
	}
	if st.chain != nil {
		h.complete(ctx, st, req)
		return
	}
	st.pending = append(st.pending, req)
	if !st.connecting {
		h.startConnect(ctx, st)
	}
}

// reply delivers a result unless the caller gave up.
func (h *hub) reply(req *acquireReq, r acquireRes) {
	if req.state.CompareAndSwap(0, 1) {
		req.reply <- r
	}
}

// complete opens the loopback listener of a request on the live client.
func (h *hub) complete(ctx context.Context, st *hubState, req *acquireReq) {
	if !req.state.CompareAndSwap(0, 1) {
		return
	}
	f, err := h.newForward(ctx, req.host, req.port)
	if err != nil {
		req.reply <- acquireRes{err: err}
		return
	}
	st.fwds[f] = struct{}{}
	h.disarmIdle(st)
	req.reply <- acquireRes{addr: f.addr, fwd: f}
}

// onAbandon drops the requests whose callers left and, when nobody is left to
// use the connection being made, stops making it.
func (h *hub) onAbandon(st *hubState) {
	live := st.pending[:0]
	for _, req := range st.pending {
		if req.state.Load() != 2 {
			live = append(live, req)
		}
	}
	st.pending = live
	if len(live) == 0 && len(st.fwds) == 0 && st.cancelConnect != nil {
		st.cancelConnect()
	}
}

func (h *hub) startConnect(ctx context.Context, st *hubState) {
	st.connecting = true
	cctx, cancel := context.WithCancel(ctx)
	st.cancelConnect = cancel
	h.wg.Add(1)
	h.m.s.goTask("sshconn.connect", func(context.Context) error {
		defer h.wg.Done()
		att := &attempt{s: h.m.s, kept: h.kept, noteJump: h.noteJump}
		ch, err := att.connect(cctx, h.id)
		cancel()
		select {
		case h.connCh <- connResult{ch: ch, err: err}:
		case <-h.done:
			if ch != nil {
				ch.close()
			}
		}
		return nil
	})
}

func (h *hub) onConnected(ctx context.Context, st *hubState, res connResult) {
	st.connecting = false
	pending := st.pending
	st.pending = nil
	if res.err != nil {
		h.m.s.log.WarnContext(ctx, "ssh connect failed", "error_code", string(errcode.CodeOf(res.err)))
		for _, req := range pending {
			h.reply(req, acquireRes{err: res.err})
		}
		return
	}
	st.chain = res.ch
	st.gen++
	h.mu.Lock()
	h.client = res.ch.client
	h.chainIDs = res.ch.ids
	h.mu.Unlock()
	h.watchClient(st.gen, res.ch.client)
	st.misses, st.outstand = 0, false
	h.armKeepalive(st)
	for _, req := range pending {
		h.complete(ctx, st, req)
	}
	h.armIdle(st)
}

// watchClient reports the client's end to the actor.
func (h *hub) watchClient(gen uint64, client *ssh.Client) {
	h.wg.Add(1)
	h.m.s.goTask("sshconn.client-wait", func(context.Context) error {
		defer h.wg.Done()
		waitClient(client)
		select {
		case h.deadCh <- gen:
		case <-h.done:
		}
		return nil
	})
}

// onDead handles a client that ended on its own. Forwards keep their local
// listeners but lose their open connections, which are not replayed; the actor
// reconnects once so new connections can go through.
func (h *hub) onDead(ctx context.Context, st *hubState) {
	h.dropClient(st)
	if len(st.fwds) == 0 {
		return
	}
	if st.reconnected {
		h.m.s.log.WarnContext(ctx, "ssh client dropped again; not reconnecting until a new forward")
		return
	}
	st.reconnected = true
	h.m.s.log.WarnContext(ctx, "ssh client dropped; reconnecting once")
	h.startConnect(ctx, st)
}

func (h *hub) dropClient(st *hubState) {
	h.mu.Lock()
	h.client = nil
	h.mu.Unlock()
	if st.chain != nil {
		st.chain.close()
		st.chain = nil
	}
	h.stopKeepalive(st)
	for f := range st.fwds {
		f.dropConns()
	}
}

// armIdle starts the idle countdown when a live client has no forwards.
func (h *hub) armIdle(st *hubState) {
	if st.chain == nil || len(st.fwds) > 0 || st.idleStop != nil {
		return
	}
	t := h.m.s.clk.NewTimer(IdleTimeout)
	st.idleC, st.idleStop = t.C(), t.Stop
}

func (h *hub) disarmIdle(st *hubState) {
	if st.idleStop != nil {
		st.idleStop()
	}
	st.idleC, st.idleStop = nil, nil
}

// shutdown closes everything the actor owns. It runs when the actor ends for
// any reason: idle, a vault lock, a close.
func (h *hub) shutdown(st *hubState) {
	close(h.done)
	h.m.remove(h)
	h.stopKeepalive(st)
	h.disarmIdle(st)
	h.mu.Lock()
	h.client = nil
	h.mu.Unlock()
	// The client closes first: a connection still opening its channel is
	// unblocked by that, so closing the forwards cannot wait on it.
	if st.chain != nil {
		st.chain.close()
	}
	for f := range st.fwds {
		f.close()
	}
	for _, req := range st.pending {
		h.reply(req, acquireRes{err: errHubClosed})
	}
	h.wg.Wait()
	for id, v := range h.kept {
		clear(v)
		delete(h.kept, id)
	}
}
