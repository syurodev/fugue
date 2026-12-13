package sshfake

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

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/supervise"
)

// Loopback is the address the servers listen on.
const Loopback = "127.0.0.1"

var (
	errKeyRefused      = errors.New("key refused")
	errPasswordRefused = errors.New("password refused")
)

// Server is an SSH server in x/crypto's server mode on Loopback. It records
// what the client asked for so a test can assert on it.
type Server struct {
	t        TB
	ln       net.Listener
	HostKey  ssh.Signer
	cfg      *ssh.ServerConfig
	Port     int
	Accepted atomic.Int32
	Ended    atomic.Int32 // connections whose handshake ran and have ended

	mu         sync.Mutex
	conns      []net.Conn
	requests   []string // global and channel requests seen
	firstBytes []byte   // what the client sent first
	authOK     func(user string, key ssh.PublicKey) bool
	password   string
	hosts      map[string]string

	// Behaviour switches.
	MuteKeepalive atomic.Bool
	RefuseChannel atomic.Bool  // refuse direct-tcpip
	StallChannel  atomic.Bool  // never answer direct-tcpip
	ChannelOpens  atomic.Int32 // direct-tcpip requests received
	RefuseSession atomic.Bool
	HangHandshake atomic.Bool // accept TCP and say nothing
	RefuseAll     atomic.Bool // close at once
	DropAfterAuth atomic.Bool // finish the handshake, then close
	wg            sync.WaitGroup
}

// ListenPort is the TCP port of a listener.
func ListenPort(t TB, ln net.Listener) int {
	t.Helper()
	addr, ok := ln.Addr().(*net.TCPAddr)
	if !ok {
		t.Fatalf("listener address %v is not TCP", ln.Addr())
	}
	return addr.Port
}

// NewHostSigner makes a throwaway ed25519 host key.
func NewHostSigner(t TB) ssh.Signer {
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

// Start starts a server that accepts the keys of authOK.
func Start(t TB, hostKey ssh.Signer, authOK func(string, ssh.PublicKey) bool) *Server {
	t.Helper()
	s := &Server{t: t, HostKey: hostKey, authOK: authOK}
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
	ln, err := lc.Listen(t.Context(), "tcp", Loopback+":0")
	if err != nil {
		t.Fatal(err)
	}
	s.ln = ln
	s.Port = ListenPort(t, ln)
	s.wg.Add(1)
	supervise.Go(t.Context(), "fakessh.accept", func(ctx context.Context) error {
		defer s.wg.Done()
		for {
			c, aerr := ln.Accept()
			if aerr != nil {
				return nil
			}
			s.Accepted.Add(1)
			s.track(c)
			s.wg.Add(1)
			supervise.Go(ctx, "fakessh.conn", func(ctx context.Context) error {
				defer s.wg.Done()
				s.serve(ctx, c)
				return nil
			})
		}
	})
	t.Cleanup(s.Stop)
	return s
}

// Allow replaces the set of keys the server accepts.
func (s *Server) Allow(keys ...ssh.Signer) {
	s.mu.Lock()
	s.authOK = Authorizing(keys...)
	s.mu.Unlock()
}

// SetPassword sets the password the server accepts.
func (s *Server) SetPassword(pw string) {
	s.mu.Lock()
	s.password = pw
	s.mu.Unlock()
}

func (s *Server) track(c net.Conn) {
	s.mu.Lock()
	s.conns = append(s.conns, c)
	s.mu.Unlock()
}

// DropAll closes every client connection, as a server dying mid-stream does.
func (s *Server) DropAll() {
	s.mu.Lock()
	conns := append([]net.Conn(nil), s.conns...)
	s.mu.Unlock()
	for _, c := range conns {
		closeQuietly(c)
	}
}

// Stop closes the listener and every connection.
func (s *Server) Stop() {
	closeQuietly(s.ln)
	s.DropAll()
	s.wg.Wait()
}

func (s *Server) record(what string) {
	s.mu.Lock()
	s.requests = append(s.requests, what)
	s.mu.Unlock()
}

// Seen lists the global and channel requests the server received.
func (s *Server) Seen() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]string(nil), s.requests...)
}

// captureConn tees the first bytes the client sends.
type captureConn struct {
	net.Conn
	s *Server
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

func (s *Server) serve(ctx context.Context, raw net.Conn) {
	if s.HangHandshake.Load() {
		copyQuietly(io.Discard, raw)
		return
	}
	if s.RefuseAll.Load() {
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
		s.Ended.Add(1)
	}()
	if s.DropAfterAuth.Load() {
		return
	}
	var inner sync.WaitGroup
	inner.Add(1)
	supervise.Go(ctx, "fakessh.reqs", func(context.Context) error {
		defer inner.Done()
		for r := range reqs {
			s.record("global:" + r.Type)
			muted := r.Type == "keepalive@openssh.com" && s.MuteKeepalive.Load()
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

func (s *Server) channel(ctx context.Context, nc ssh.NewChannel) {
	switch nc.ChannelType() {
	case "direct-tcpip":
		s.directTCPIP(ctx, nc)
	case "session":
		if s.RefuseSession.Load() {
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

func (s *Server) directTCPIP(ctx context.Context, nc ssh.NewChannel) {
	s.ChannelOpens.Add(1)
	if s.StallChannel.Load() {
		<-ctx.Done()
		return
	}
	var p struct {
		Host     string
		Port     uint32
		OrigHost string
		OrigPort uint32
	}
	if err := ssh.Unmarshal(nc.ExtraData(), &p); err != nil || s.RefuseChannel.Load() {
		reject(nc, ssh.Prohibited)
		return
	}
	var d net.Dialer
	target, err := d.DialContext(ctx, "tcp", net.JoinHostPort(s.resolve(p.Host), strconv.Itoa(int(p.Port))))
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

// OfferedStrictKEX reports whether the client offered strict key exchange.
func (s *Server) OfferedStrictKEX() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return bytes.Contains(s.firstBytes, []byte("kex-strict-c-v00@openssh.com"))
}

// Echo is a TCP server that echoes what it reads: the "remote" a tunnel
// forwards to.
type Echo struct {
	ln   net.Listener
	Port int
	wg   sync.WaitGroup
}

// StartEcho starts a loopback server that echoes what it is sent.
func StartEcho(t TB) *Echo {
	t.Helper()
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "tcp", Loopback+":0")
	if err != nil {
		t.Fatal(err)
	}
	e := &Echo{ln: ln, Port: ListenPort(t, ln)}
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
				if _, err := io.Copy(c, c); err != nil {
					return nil
				}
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

// TB is the part of testing.TB the server uses.
type TB interface {
	Helper()
	Fatal(args ...any)
	Fatalf(format string, args ...any)
	Context() context.Context
	Cleanup(fn func())
}

func closeQuietly(c io.Closer) {
	if err := c.Close(); err != nil {
		return
	}
}

// copyQuietly copies until either side ends; that is how a connection ends.
func copyQuietly(dst io.Writer, src io.Reader) {
	if _, err := io.Copy(dst, src); err != nil {
		return
	}
}

// Authorizing accepts exactly the public keys of keys.
func Authorizing(keys ...ssh.Signer) func(string, ssh.PublicKey) bool {
	return func(_ string, k ssh.PublicKey) bool {
		for _, s := range keys {
			if bytes.Equal(s.PublicKey().Marshal(), k.Marshal()) {
				return true
			}
		}
		return false
	}
}

// Alias makes the server dial address when a client asks for host: a test can
// tunnel to a name such as db.example.internal that lives on loopback.
func (s *Server) Alias(host, address string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.hosts == nil {
		s.hosts = map[string]string{}
	}
	s.hosts[host] = address
}

func (s *Server) resolve(host string) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	if address, ok := s.hosts[host]; ok {
		return address
	}
	return host
}
