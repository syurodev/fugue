package sshconn

import (
	"context"
	"io"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// Timeouts and intervals from ssh.mdx §13.
const (
	// DialTimeout bounds name resolution plus the TCP connect, and, separately,
	// the SSH handshake, of one hop.
	DialTimeout = 15 * time.Second
	// IdleTimeout is how long a client with no users stays open (SSH-10).
	IdleTimeout = 10 * time.Minute
	// KeepaliveInterval is the time between keepalive@openssh.com requests.
	KeepaliveInterval = 30 * time.Second
	// KeepaliveMisses is how many unanswered intervals make a client dead.
	KeepaliveMisses = 3
	// MaxForwards is the most forwards open at once for one configuration.
	MaxForwards = 64
	// maxChannels bounds the connections copying at once for one
	// configuration, across its forwards.
	maxChannels = 256
)

// phase is a deadline on the injected clock for a blocking call that cannot
// take a context: when it fires, or the parent context ends, it cancels its
// context and closes the closers, which unblocks the call. end disarms it.
type phase struct {
	timer  clock.Timer
	stop   chan struct{}
	once   sync.Once
	fired  atomic.Bool
	cancel context.CancelFunc
	wait   func()
}

// startPhase arms a deadline of DialTimeout. The returned context ends when the deadline
// fires, the parent ends or end is called.
func (s *Service) startPhase(ctx context.Context, closers ...io.Closer) (context.Context, *phase) {
	pctx, cancel := context.WithCancel(ctx)
	p := &phase{timer: s.clk.NewTimer(DialTimeout), stop: make(chan struct{}), cancel: cancel}
	task := s.goTask("sshconn.deadline", func(context.Context) error {
		select {
		case <-p.timer.C():
			p.fired.Store(true)
		case <-ctx.Done():
		case <-p.stop:
			return nil
		}
		cancel()
		for _, c := range closers {
			closeQuietly(c)
		}
		return nil
	})
	p.wait = func() { waitTask(task) }
	return pctx, p
}

// end disarms the deadline and reports whether it fired before.
func (p *phase) end() bool {
	p.timer.Stop()
	p.once.Do(func() { close(p.stop) })
	p.wait()
	p.cancel()
	return p.fired.Load()
}
