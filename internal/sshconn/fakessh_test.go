package sshconn

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"fmt"
	"io"
	"net"
	"strconv"
	"sync"
	"sync/atomic"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/supervise"
)

const loopback = "127.0.0.1"

var (
	errKeyRefused      = errors.New("key refused")
	errPasswordRefused = errors.New("password refused")
)

// fakeSSH is an SSH server in x/crypto's server mode on loopback. It records
// what the client asked for so a test can assert on it.
type fakeSSH struct {
	t        *testing.T
	ln       net.Listener
	hostKey  ssh.Signer
	cfg      *ssh.ServerConfig
	port     int
	accepted atomic.Int32
	ended    atomic.Int32 // connections whose handshake ran and have ended

	mu         sync.Mutex
	conns      []net.Conn
	requests   []string // global and channel requests seen
	firstBytes []byte   // what the client sent first
	authOK     func(user string, key ssh.PublicKey) bool
	password   string

	// Behaviour switches.
	muteKeepalive atomic.Bool
	refuseChannel atomic.Bool  // refuse direct-tcpip
	stallChannel  atomic.Bool  // never answer direct-tcpip
	channelOpens  atomic.Int32 // direct-tcpip requests received
	refuseSession atomic.Bool
	hangHandshake atomic.Bool // accept TCP and say nothing
	refuseAll     atomic.Bool // close at once
	dropAfterAuth atomic.Bool // finish the handshake, then close
	wg            sync.WaitGroup
}

func listenPort(t *testing.T, ln net.Listener) int {
	t.Helper()
	addr, ok := ln.Addr().(*net.TCPAddr)
	if !ok {
		t.Fatalf("listener address %v is not TCP", ln.Addr())
	}
	return addr.Port
}

func newHostSigner(t *testing.T) ssh.Signer {
	t.Helper()
	_, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	return signer
}

// startFakeSSH starts a server that accepts the keys of authOK.
func startFakeSSH(t *testing.T, hostKey ssh.Signer, authOK func(string, ssh.PublicKey) bool) *fakeSSH {
	t.Helper()
	s := &fakeSSH{t: t, hostKey: hostKey, authOK: authOK}
	s.cfg = &ssh.ServerConfig{
		PublicKeyCallback: func(c ssh.ConnMetadata, k ssh.PublicKey) (*ssh.Permissions, error) {
			s.mu.Lock()
			ok := s.authOK
			s.mu.Unlock()
			if ok != nil && ok(c.User(), k) {
				return &ssh.Permissions{}, nil
			}
			return nil, errKeyRefused
		},
		PasswordCallback: func(_ ssh.ConnMetadata, pw []byte) (*ssh.Permissions, error) {
			s.mu.Lock()
			want := s.password
			s.mu.Unlock()
			if want != "" && string(pw) == want {
				return &ssh.Permissions{}, nil
			}
			return nil, errPasswordRefused
		},
	}
	s.cfg.AddHostKey(hostKey)
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "tcp", loopback+":0")
	if err != nil {
		t.Fatal(err)
	}
	s.ln = ln
	s.port = listenPort(t, ln)
	s.wg.Add(1)
	supervise.Go(t.Context(), "fakessh.accept", func(ctx context.Context) error {
		defer s.wg.Done()
		for {
			c, aerr := ln.Accept()
			if aerr != nil {
				return nil
			}
			s.accepted.Add(1)
			s.track(c)
			s.wg.Add(1)
			supervise.Go(ctx, "fakessh.conn", func(ctx context.Context) error {
				defer s.wg.Done()
				s.serve(ctx, c)
				return nil
			})
		}
	})
	t.Cleanup(s.stop)
	return s
}

// allow replaces the set of keys the server accepts.
func (s *fakeSSH) allow(keys ...ssh.Signer) {
	s.mu.Lock()
	s.authOK = authorizing(keys...)
	s.mu.Unlock()
}

func (s *fakeSSH) setPassword(pw string) {
	s.mu.Lock()
	s.password = pw
	s.mu.Unlock()
}

func (s *fakeSSH) track(c net.Conn) {
	s.mu.Lock()
	s.conns = append(s.conns, c)
	s.mu.Unlock()
}

// dropAll closes every client connection, as a server dying mid-stream does.
func (s *fakeSSH) dropAll() {
	s.mu.Lock()
	conns := append([]net.Conn(nil), s.conns...)
	s.mu.Unlock()
	for _, c := range conns {
		closeQuietly(c)
	}
}

func (s *fakeSSH) stop() {
	closeQuietly(s.ln)
	s.dropAll()
	s.wg.Wait()
}

func (s *fakeSSH) record(what string) {
	s.mu.Lock()
	s.requests = append(s.requests, what)
	s.mu.Unlock()
}

func (s *fakeSSH) seen() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]string(nil), s.requests...)
}

// captureConn tees the first bytes the client sends.
type captureConn struct {
	net.Conn
	s *fakeSSH
}

func (c captureConn) Read(p []byte) (int, error) {
	n, err := c.Conn.Read(p)
	c.s.mu.Lock()
	if len(c.s.firstBytes) < 8192 {
		c.s.firstBytes = append(c.s.firstBytes, p[:n]...)
	}
	c.s.mu.Unlock()
	if err != nil {
		return n, fmt.Errorf("read: %w", err)
	}
	return n, nil
}

func (s *fakeSSH) serve(ctx context.Context, raw net.Conn) {
	if s.hangHandshake.Load() {
		copyQuietly(io.Discard, raw)
		return
	}
	if s.refuseAll.Load() {
		closeQuietly(raw)
		return
	}
	sc, chans, reqs, err := ssh.NewServerConn(captureConn{Conn: raw, s: s}, s.cfg)
	if err != nil {
		closeQuietly(raw)
		return
	}
	defer func() {
		closeQuietly(sc)
		s.ended.Add(1)
	}()
	if s.dropAfterAuth.Load() {
		return
	}
	var inner sync.WaitGroup
	inner.Add(1)
	supervise.Go(ctx, "fakessh.reqs", func(context.Context) error {
		defer inner.Done()
		for r := range reqs {
			s.record("global:" + r.Type)
			muted := r.Type == "keepalive@openssh.com" && s.muteKeepalive.Load()
			if r.WantReply && !muted {
				reply(r, true)
			}
		}
		return nil
	})
	for nc := range chans {
		inner.Add(1)
		supervise.Go(ctx, "fakessh.chan", func(ctx context.Context) error {
			defer inner.Done()
			s.channel(ctx, nc)
			return nil
		})
	}
	inner.Wait()
}

func reply(r *ssh.Request, ok bool) {
	if err := r.Reply(ok, nil); err != nil {
		return
	}
}

func reject(nc ssh.NewChannel, reason ssh.RejectionReason) {
	if err := nc.Reject(reason, "refused"); err != nil {
		return
	}
}

func (s *fakeSSH) channel(ctx context.Context, nc ssh.NewChannel) {
	switch nc.ChannelType() {
	case "direct-tcpip":
		s.directTCPIP(ctx, nc)
	case "session":
		if s.refuseSession.Load() {
			reject(nc, ssh.Prohibited)
			return
		}
		ch, reqs, err := nc.Accept()
		if err != nil {
			return
		}
		for r := range reqs {
			s.record("session:" + r.Type)
			if r.WantReply {
				reply(r, false)
			}
		}
		closeQuietly(ch)
	default:
		reject(nc, ssh.UnknownChannelType)
	}
}

func (s *fakeSSH) directTCPIP(ctx context.Context, nc ssh.NewChannel) {
	s.channelOpens.Add(1)
	if s.stallChannel.Load() {
		<-ctx.Done()
		return
	}
	var p struct {
		Host     string
		Port     uint32
		OrigHost string
		OrigPort uint32
	}
	if err := ssh.Unmarshal(nc.ExtraData(), &p); err != nil || s.refuseChannel.Load() {
		reject(nc, ssh.Prohibited)
		return
	}
	var d net.Dialer
	target, err := d.DialContext(ctx, "tcp", net.JoinHostPort(p.Host, strconv.Itoa(int(p.Port))))
	if err != nil {
		reject(nc, ssh.ConnectionFailed)
		return
	}
	ch, reqs, err := nc.Accept()
	if err != nil {
		closeQuietly(target)
		return
	}
	supervise.Go(ctx, "fakessh.discard", func(context.Context) error {
		ssh.DiscardRequests(reqs)
		return nil
	})
	var cp sync.WaitGroup
	cp.Add(1)
	supervise.Go(ctx, "fakessh.copy", func(context.Context) error {
		defer cp.Done()
		copyQuietly(ch, target)
		closeQuietly(ch)
		return nil
	})
	copyQuietly(target, ch)
	closeQuietly(target)
	closeQuietly(ch)
	cp.Wait()
}

func (s *fakeSSH) offeredStrictKEX() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Contains(s.firstBytes, []byte("kex-strict-c-v00@openssh.com"))
}

// echoServer is a TCP server that echoes what it reads: the "remote" a tunnel
// forwards to.
type echoServer struct {
	ln   net.Listener
	port int
	wg   sync.WaitGroup
}

func startEcho(t *testing.T) *echoServer {
	t.Helper()
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "tcp", loopback+":0")
	if err != nil {
		t.Fatal(err)
	}
	e := &echoServer{ln: ln, port: listenPort(t, ln)}
	var mu sync.Mutex
	var conns []net.Conn
	e.wg.Add(1)
	supervise.Go(t.Context(), "echo.accept", func(ctx context.Context) error {
		defer e.wg.Done()
		for {
			c, aerr := ln.Accept()
			if aerr != nil {
				return nil
			}
			mu.Lock()
			conns = append(conns, c)
			mu.Unlock()
			e.wg.Add(1)
			supervise.Go(ctx, "echo.conn", func(context.Context) error {
				defer e.wg.Done()
				copyQuietly(c, c)
				closeQuietly(c)
				return nil
			})
		}
	})
	t.Cleanup(func() {
		closeQuietly(ln)
		mu.Lock()
		for _, c := range conns {
			closeQuietly(c)
		}
		mu.Unlock()
		e.wg.Wait()
	})
	return e
}
