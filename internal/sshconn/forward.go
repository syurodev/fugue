package sshconn

import (
	"context"
	"net"
	"strconv"
	"sync"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// forward is one loopback listener and the connections copying through it.
type forward struct {
	h    *hub
	host string
	port int
	ln   net.Listener
	addr string

	mu     sync.Mutex
	conns  map[net.Conn]struct{}
	closed bool
	wg     sync.WaitGroup
	// quit is closed by close so a connection still opening its channel
	// stops waiting for it.
	quit chan struct{}
}

// newForward listens on 127.0.0.1 only (SSH-08) and starts accepting.
func (h *hub) newForward(ctx context.Context, host string, port int) (*forward, error) {
	var lc net.ListenConfig
	ln, err := lc.Listen(ctx, "tcp4", "127.0.0.1:0")
	if err != nil {
		return nil, errcode.Wrap(errcode.Unavailable, "listen on loopback", err)
	}
	if tcp, ok := ln.Addr().(*net.TCPAddr); !ok || !tcp.IP.IsLoopback() {
		closeQuietly(ln)
		return nil, errcode.New(errcode.Internal, "the forward listener is not on loopback")
	}
	f := &forward{h: h, host: host, port: port, ln: ln, addr: ln.Addr().String(), conns: make(map[net.Conn]struct{}), quit: make(chan struct{})}
	f.wg.Add(1)
	h.m.s.goTask("sshconn.forward-accept", func(context.Context) error {
		defer f.wg.Done()
		for {
			local, err := f.ln.Accept()
			if err != nil {
				return nil
			}
			f.serve(local)
		}
	})
	return f, nil
}

// begin registers a connection and counts its task; false when the forward is
// closed or the configuration is at its channel limit.
func (f *forward) begin(c net.Conn) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.closed {
		return false
	}
	f.conns[c] = struct{}{}
	f.wg.Add(1)
	return true
}

func (f *forward) track(c net.Conn) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.closed {
		return false
	}
	f.conns[c] = struct{}{}
	return true
}

func (f *forward) untrack(c net.Conn) {
	f.mu.Lock()
	delete(f.conns, c)
	f.mu.Unlock()
}

func (f *forward) serve(local net.Conn) {
	client := f.h.currentClient()
	if client == nil || f.h.channels.Add(1) > maxChannels {
		if client != nil {
			f.h.channels.Add(-1)
		}
		closeQuietly(local)
		return
	}
	if !f.begin(local) {
		f.h.channels.Add(-1)
		closeQuietly(local)
		return
	}
	f.h.m.s.goTask("sshconn.forward-conn", func(ctx context.Context) error {
		defer f.wg.Done()
		defer f.h.channels.Add(-1)
		defer f.untrack(local)
		f.pipe(ctx, client, local)
		return nil
	})
}

// pipe opens a direct-tcpip channel and copies both ways until either side
// ends, then closes both.
func (f *forward) pipe(ctx context.Context, client *ssh.Client, local net.Conn) {
	defer closeQuietly(local)
	remote, _, err := f.h.m.s.dialChannel(ctx, client, net.JoinHostPort(f.host, strconv.Itoa(f.port)), f.quit)
	if err != nil {
		return
	}
	defer closeQuietly(remote)
	if !f.track(remote) {
		return
	}
	defer f.untrack(remote)
	closeBoth := func() {
		closeQuietly(local)
		closeQuietly(remote)
	}
	f.wg.Add(1)
	second := f.h.m.s.goTask("sshconn.forward-copy", func(context.Context) error {
		defer f.wg.Done()
		copyQuietly(local, remote)
		closeBoth()
		return nil
	})
	copyQuietly(remote, local)
	closeBoth()
	waitTask(second)
}

// dropConns closes the open connections but keeps the listener.
func (f *forward) dropConns() {
	f.mu.Lock()
	conns := make([]net.Conn, 0, len(f.conns))
	for c := range f.conns {
		conns = append(conns, c)
	}
	f.mu.Unlock()
	for _, c := range conns {
		closeQuietly(c)
	}
}

// close stops the listener, closes every connection and waits for the tasks.
func (f *forward) close() {
	f.mu.Lock()
	already := f.closed
	f.closed = true
	f.mu.Unlock()
	if !already {
		close(f.quit)
		closeQuietly(f.ln)
		f.dropConns()
	}
	f.wg.Wait()
}

// channelOpen is a direct-tcpip open in flight. The library call takes no
// context, so an open that is given up on is abandoned: its late result is
// closed, and the call itself ends at the latest when the client closes.
type channelOpen struct {
	mu        sync.Mutex
	abandoned bool
	result    chan channelResult // buffered, one result
}

type channelResult struct {
	conn net.Conn
	err  error
}

// deliver hands the result over, or closes the connection when nobody waits.
func (o *channelOpen) deliver(r channelResult) {
	o.mu.Lock()
	defer o.mu.Unlock()
	if o.abandoned {
		closeQuietly(r.conn)
		return
	}
	o.result <- r
}

// abandon gives up on the open and closes a result that already arrived.
func (o *channelOpen) abandon() {
	o.mu.Lock()
	defer o.mu.Unlock()
	o.abandoned = true
	select {
	case r := <-o.result:
		closeQuietly(r.conn)
	default:
	}
}

// dialChannel opens a direct-tcpip channel to addr within DialTimeout. It
// stops early when ctx ends or quit closes (nil never closes).
func (s *Service) dialChannel(ctx context.Context, client *ssh.Client, addr string, quit <-chan struct{}) (net.Conn, bool, error) {
	open := &channelOpen{result: make(chan channelResult, 1)}
	s.goTask("sshconn.channel-open", func(context.Context) error {
		c, err := client.Dial("tcp", addr)
		open.deliver(channelResult{conn: c, err: err})
		return nil
	})
	pctx, ph := s.startPhase(ctx)
	select {
	case r := <-open.result:
		ph.end()
		if r.err != nil {
			return nil, false, errcode.New(errcode.SSHConnectFailed, "opening the channel failed")
		}
		return r.conn, false, nil
	case <-pctx.Done():
		timedOut := ph.end()
		open.abandon()
		return nil, timedOut, errcode.New(errcode.SSHConnectFailed, "opening the channel was interrupted")
	case <-quit:
		ph.end()
		open.abandon()
		return nil, false, errcode.New(errcode.SSHConnectFailed, "opening the channel was interrupted")
	}
}
