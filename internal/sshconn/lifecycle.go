package sshconn

import (
	"context"
	"slices"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// cancelOnLock returns a context that a vault lock cancels, and the function
// that releases it.
func (s *Service) cancelOnLock(ctx context.Context) (context.Context, func()) {
	ctx, cancel := context.WithCancel(ctx)
	s.memMu.Lock()
	s.testSeq++
	id := s.testSeq
	s.tests[id] = cancel
	s.memMu.Unlock()
	return ctx, func() {
		s.memMu.Lock()
		delete(s.tests, id)
		s.memMu.Unlock()
		cancel()
	}
}

// cancelTests cancels every running Test. It only cancels, so the lock guard
// may call it.
func (s *Service) cancelTests() {
	s.memMu.Lock()
	cancels := make([]context.CancelFunc, 0, len(s.tests))
	for _, c := range s.tests {
		cancels = append(cancels, c)
	}
	s.memMu.Unlock()
	for _, c := range cancels {
		c()
	}
}

// keepTrusted keeps the trusted fingerprints of an update only when the host
// and port they were trusted for did not change.
func keepTrusted(prev *body, c *Config) []string {
	if prev.Host != c.Host || prev.Port != c.Port {
		return nil
	}
	return prev.TrustedHostKeys
}

// stopStaleClient closes the open client of a configuration whose connection
// values or secret just changed: it was made from the old ones.
func (s *Service) stopStaleClient(id string, isNew bool, prev, next *body, in *SaveInput) {
	if !isNew && (connectionChanged(prev, next) || !in.Secret.IsZero() || in.ClearSecret) {
		s.tunnels.stopUsing(id)
	}
}

// connectionChanged reports a change to what a client is made from; a rename
// or a scope-free edit is not one.
func connectionChanged(old, next *body) bool {
	return old.Host != next.Host || old.Port != next.Port || old.User != next.User || old.Auth != next.Auth ||
		old.KeyPath != next.KeyPath || old.SaveMode != next.SaveMode || old.ProxyJumpID != next.ProxyJumpID
}

// noteJump records the jump of the configuration being connected as soon as it
// is known, so an edit of it during the connect stops this actor too.
func (h *hub) noteJump(id string) {
	h.mu.Lock()
	h.chainIDs = []string{id}
	h.mu.Unlock()
}

// uses reports whether the hub's configuration, or a jump of its current
// chain, is id.
func (h *hub) uses(id string) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.id == id || slices.Contains(h.chainIDs, id)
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
