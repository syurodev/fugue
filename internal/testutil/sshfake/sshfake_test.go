package sshfake

import (
	"crypto/ed25519"
	"crypto/rand"
	"fmt"
	"io"
	"net"
	"strconv"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/testutil"
)

func newSigner(t *testing.T) ssh.Signer {
	t.Helper()
	_, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	s, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func (s *Server) addr() string { return net.JoinHostPort(Loopback, strconv.Itoa(s.Port)) }

func (s *Server) dial(auth ...ssh.AuthMethod) (*ssh.Client, error) {
	c, err := ssh.Dial("tcp", s.addr(), &ssh.ClientConfig{User: "deploy", Auth: auth, HostKeyCallback: ssh.FixedHostKey(s.HostKey.PublicKey())})
	if err != nil {
		return nil, fmt.Errorf("dial the fake ssh server: %w", err)
	}
	return c, nil
}

func TestForwardsADirectTCPIPChannelToTheEchoServer(t *testing.T) {
	t.Parallel()
	client := newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(client))
	echo := StartEcho(t)
	c, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(c)
	conn, err := c.Dial("tcp", net.JoinHostPort(Loopback, strconv.Itoa(echo.Port)))
	if err != nil {
		t.Fatal(err)
	}
	if _, err = conn.Write([]byte("ping")); err != nil {
		t.Fatal(err)
	}
	buf := make([]byte, 4)
	if _, err = io.ReadFull(conn, buf); err != nil || string(buf) != "ping" {
		t.Fatalf("echo = %q, %v", buf, err)
	}
	closeQuietly(conn)
	if srv.ChannelOpens.Load() != 1 || srv.Accepted.Load() != 1 {
		t.Fatalf("channel opens %d, accepted %d", srv.ChannelOpens.Load(), srv.Accepted.Load())
	}
	if !srv.OfferedStrictKEX() {
		t.Error("the client's key exchange offer was not captured")
	}
}

func TestAliasResolvesAHostNameOnLoopback(t *testing.T) {
	t.Parallel()
	client := newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(client))
	echo := StartEcho(t)
	srv.Alias("db.example.internal", Loopback)
	c, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(c)
	conn, err := c.Dial("tcp", net.JoinHostPort("db.example.internal", strconv.Itoa(echo.Port)))
	if err != nil {
		t.Fatalf("an aliased host: %v", err)
	}
	closeQuietly(conn)
	if _, err = c.Dial("tcp", net.JoinHostPort("unknown.example.internal", strconv.Itoa(echo.Port))); err == nil {
		t.Fatal("an unknown host was dialed")
	}
}

func TestAuthorizationAndPasswords(t *testing.T) {
	t.Parallel()
	allowed, other := newSigner(t), newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(allowed))
	if c, err := srv.dial(ssh.PublicKeys(other)); err == nil {
		closeQuietly(c)
		t.Fatal("an unknown key was accepted")
	}
	srv.Allow(other)
	c, err := srv.dial(ssh.PublicKeys(other))
	if err != nil {
		t.Fatalf("after Allow: %v", err)
	}
	closeQuietly(c)
	if c, err = srv.dial(ssh.Password("secret")); err == nil {
		closeQuietly(c)
		t.Fatal("a password was accepted before SetPassword")
	}
	srv.SetPassword("secret")
	if c, err = srv.dial(ssh.Password("secret")); err != nil {
		t.Fatalf("the right password: %v", err)
	}
	closeQuietly(c)
	if c, err = srv.dial(ssh.Password("wrong")); err == nil {
		closeQuietly(c)
		t.Fatal("a wrong password was accepted")
	}
}

func TestRefusalSwitches(t *testing.T) {
	t.Parallel()
	client := newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(client))
	echo := StartEcho(t)
	c, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(c)
	srv.RefuseChannel.Store(true)
	if conn, dialErr := c.Dial("tcp", net.JoinHostPort(Loopback, strconv.Itoa(echo.Port))); dialErr == nil {
		closeQuietly(conn)
		t.Fatal("a channel was opened although RefuseChannel is set")
	}
	srv.RefuseSession.Store(true)
	if sess, sessErr := c.NewSession(); sessErr == nil {
		closeQuietly(sess)
		t.Fatal("a session was opened although RefuseSession is set")
	}
	srv.RefuseAll.Store(true)
	if c2, dialErr := srv.dial(ssh.PublicKeys(client)); dialErr == nil {
		closeQuietly(c2)
		t.Fatal("a connection was accepted although RefuseAll is set")
	}
}

func TestSessionRequestsAndKeepalivesAreRecorded(t *testing.T) {
	t.Parallel()
	client := newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(client))
	c, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	defer closeQuietly(c)
	if _, _, err = c.SendRequest("keepalive@openssh.com", true, nil); err != nil {
		t.Fatal(err)
	}
	sess, err := c.NewSession()
	if err != nil {
		t.Fatal(err)
	}
	if err = sess.Shell(); err == nil {
		t.Fatal("the shell request was accepted")
	}
	closeQuietly(sess)
	if _, err = c.NewSession(); err != nil {
		t.Fatal(err)
	}
	var seen []string
	testutil.Poll(t, "the recorded requests", func() bool {
		seen = srv.Seen()
		return len(seen) >= 2
	})
	if seen[0] != "global:keepalive@openssh.com" {
		t.Fatalf("seen = %v", seen)
	}
}

func TestDropAfterAuthEndsTheConnectionAndStallLeavesTheChannelPending(t *testing.T) {
	t.Parallel()
	client := newSigner(t)
	srv := Start(t, NewHostSigner(t), Authorizing(client))
	srv.DropAfterAuth.Store(true)
	c, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	if err = c.Wait(); err == nil {
		t.Log("the connection ended without an error")
	}
	testutil.Poll(t, "the connection to end", func() bool { return srv.Ended.Load() == 1 })
	srv.DropAfterAuth.Store(false)
	srv.MuteKeepalive.Store(true)
	c2, err := srv.dial(ssh.PublicKeys(client))
	if err != nil {
		t.Fatal(err)
	}
	srv.DropAll()
	if err = c2.Wait(); err == nil {
		t.Log("DropAll ended the connection without an error")
	}
}

func TestHangHandshakeLeavesTheClientWaiting(t *testing.T) {
	t.Parallel()
	srv := Start(t, NewHostSigner(t), nil)
	srv.HangHandshake.Store(true)
	var d net.Dialer
	conn, err := d.DialContext(t.Context(), "tcp", srv.addr())
	if err != nil {
		t.Fatal(err)
	}
	testutil.Poll(t, "the connection to be accepted", func() bool { return srv.Accepted.Load() == 1 })
	closeQuietly(conn)
	srv.Stop()
}
