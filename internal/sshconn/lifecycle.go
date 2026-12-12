package sshconn

import (
	"context"
	"slices"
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
