package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/rsa"
	"errors"
	"io"
	"net"
	"strconv"
	"sync"
	"testing"

	"connectrpc.com/connect"
	"golang.org/x/crypto/ssh"

	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
)

// Test and TrustHostKey of both hosts against one SSH server of the test
// (FUG-671): the same steps, and a key trusted by either host holds on the
// other.

const (
	sshRemoteUser  = "deploy"
	sshRemoteLogin = "remote-login-7c1a"
)

// sshFake logs what goes wrong inside the fake server, which the test sees as
// a failed step.
func sshFake(t *testing.T, errs ...error) {
	t.Helper()
	if err := errors.Join(errs...); err != nil {
		t.Logf("the fake ssh server: %v", err)
	}
}

// sshRemoteKeys are two host keys, so that the order in which a client offers
// algorithms decides which one it is shown.
func sshRemoteKeys(t *testing.T) []ssh.Signer {
	t.Helper()
	edwards := ed25519.NewKeyFromSeed(make([]byte, ed25519.SeedSize))
	other, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatalf("make an rsa key: %v", err)
	}
	out := make([]ssh.Signer, 0, 2)
	for _, key := range []any{edwards, other} {
		signer, err := ssh.NewSignerFromKey(key)
		if err != nil {
			t.Fatalf("make a signer: %v", err)
		}
		out = append(out, signer)
	}
	return out
}

// startSSHRemote serves password logins, session channels and direct-tcpip
// channels on loopback, and returns its port.
func startSSHRemote(t *testing.T) uint32 {
	t.Helper()
	config := &ssh.ServerConfig{PasswordCallback: func(c ssh.ConnMetadata, password []byte) (*ssh.Permissions, error) {
		if c.User() != sshRemoteUser || string(password) != sshRemoteLogin {
			return nil, io.EOF
		}
		return &ssh.Permissions{}, nil
	}}
	for _, key := range sshRemoteKeys(t) {
		config.AddHostKey(key)
	}
	listener, err := (&net.ListenConfig{}).Listen(t.Context(), "tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	var serving sync.WaitGroup
	t.Cleanup(func() {
		sshFake(t, listener.Close())
		serving.Wait()
	})
	serving.Go(func() {
		for {
			conn, stopped := listener.Accept()
			if stopped != nil {
				return
			}
			serving.Go(func() { serveSSHRemote(t, conn, config) })
		}
	})
	_, port, err := net.SplitHostPort(listener.Addr().String())
	if err != nil {
		t.Fatalf("read the port: %v", err)
	}
	n, err := strconv.ParseUint(port, 10, 16)
	if err != nil {
		t.Fatalf("read the port: %v", err)
	}
	return uint32(n)
}

func serveSSHRemote(t *testing.T, conn net.Conn, config *ssh.ServerConfig) {
	t.Helper()
	server, channels, requests, err := ssh.NewServerConn(conn, config)
	if err != nil {
		sshFake(t, err, conn.Close())
		return
	}
	var serving sync.WaitGroup
	defer serving.Wait()
	defer func() { sshFake(t, server.Close()) }()
	serving.Go(func() { ssh.DiscardRequests(requests) })
	for open := range channels {
		switch open.ChannelType() {
		case "session":
			channel, asked, err := open.Accept()
			if err != nil {
				sshFake(t, err)
				continue
			}
			serving.Go(func() { ssh.DiscardRequests(asked) })
			serving.Go(func() {
				_, err := io.Copy(io.Discard, channel)
				sshFake(t, err, channel.Close())
			})
		case "direct-tcpip":
			serving.Go(func() { forwardSSHRemote(t, open) })
		default:
			sshFake(t, open.Reject(ssh.UnknownChannelType, ""))
		}
	}
}

func forwardSSHRemote(t *testing.T, open ssh.NewChannel) {
	t.Helper()
	var to struct {
		Host       string
		Port       uint32
		Originator string
		From       uint32
	}
	if err := ssh.Unmarshal(open.ExtraData(), &to); err != nil {
		sshFake(t, err, open.Reject(ssh.ConnectionFailed, ""))
		return
	}
	var dialer net.Dialer
	target, err := dialer.DialContext(t.Context(), "tcp", net.JoinHostPort(to.Host, strconv.Itoa(int(to.Port))))
	if err != nil {
		sshFake(t, err, open.Reject(ssh.ConnectionFailed, ""))
		return
	}
	channel, asked, err := open.Accept()
	if err != nil {
		sshFake(t, err, target.Close())
		return
	}
	var copying sync.WaitGroup
	copying.Go(func() { ssh.DiscardRequests(asked) })
	copying.Go(func() {
		_, copied := io.Copy(channel, target)
		sshFake(t, copied, channel.Close())
	})
	_, err = io.Copy(target, channel)
	sshFake(t, err, target.Close())
	copying.Wait()
}

// sshTest is every message of one Test.
func sshTest(t *testing.T, host sshHost, id string) []*sshv1.TestResponse {
	t.Helper()
	stream, err := host.client.Test(t.Context(), connect.NewRequest(&sshv1.TestRequest{Id: id}))
	if err != nil {
		t.Fatalf("test %s: %v", id, err)
	}
	defer func() {
		if err := stream.Close(); err != nil {
			t.Errorf("close the test stream: %v", err)
		}
	}()
	var out []*sshv1.TestResponse
	for stream.Receive() {
		out = append(out, stream.Msg())
	}
	if err := stream.Err(); err != nil || len(out) == 0 || out[len(out)-1].GetResult() == nil {
		t.Fatalf("the %s host ended a test with %v after %v", host.h.kind, err, out)
	}
	return out
}

func sameTest(t *testing.T, what string, want, got []*sshv1.TestResponse) {
	t.Helper()
	if len(want) != len(got) {
		t.Fatalf("%s:\nwant %v\ngot  %v", what, want, got)
	}
	for i := range want {
		sameMessage(t, what+" message "+strconv.Itoa(i), want[i], got[i])
	}
}

func sshTrust(t *testing.T, host sshHost, id string, tested []*sshv1.TestResponse) {
	t.Helper()
	failed := tested[len(tested)-1].GetResult().GetFailed()
	if failed.GetErrorCode() != "ssh.host_key_unknown" {
		t.Fatalf("the %s host did not ask to trust: %v", host.h.kind, failed)
	}
	req := &sshv1.TrustHostKeyRequest{Id: id, Fingerprint: failed.GetFingerprint()}
	sshCall(t, host.client.TrustHostKey, req)
	sshWant(t, host, "host_key_trusted", id, "")
}

func sshPassed(t *testing.T, host sshHost, tested []*sshv1.TestResponse) []*sshv1.TestResponse {
	t.Helper()
	if result := tested[len(tested)-1].GetResult(); !result.GetOk() {
		t.Fatalf("the %s host failed the test: %v", host.h.kind, result)
	}
	return tested
}

func TestRustAndGoTestSSHConnectionsAlike(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	port := startSSHRemote(t)
	s := newScratch(t, probeGoHost, "")
	seedKeyring(t, s.dataDir)
	save := func(host sshHost, name, jump string) string {
		req := sshDraft(func(c *sshv1.SshConfig) {
			c.Name, c.Host, c.Port, c.User, c.ProxyJumpId = name, "127.0.0.1", port, sshRemoteUser, jump
			c.SaveMode = sshv1.SshSaveMode_SSH_SAVE_MODE_FOREVER
		})
		req.Secret = []byte(sshRemoteLogin)
		return sshSave(t, host, req).GetId()
	}

	first := startSSHHost(t, probeGoHost, s)
	byGo, byRust := save(first, "trusted on go", ""), save(first, "trusted on rust", "")
	bastion := save(first, "bastion", "")
	jumped := save(first, "jumped", bastion)
	unknown := sshTest(t, first, byRust)
	unknownJump := sshTest(t, first, jumped)
	sshTrust(t, first, byGo, sshTest(t, first, byGo))
	passed := sshPassed(t, first, sshTest(t, first, byGo))
	first.stop()

	second := startSSHHost(t, probeRustHost, s)
	sameTest(t, "an unknown key", unknown, sshTest(t, second, byRust))
	sameTest(t, "an unknown key of a jump", unknownJump, sshTest(t, second, jumped))
	// The same key of the server's two is shown, so what Go trusted holds.
	sameTest(t, "a trusted key", passed, sshTest(t, second, byGo))
	sshTrust(t, second, byRust, unknown)
	sshTrust(t, second, bastion, unknownJump)
	sshTrust(t, second, jumped, sshTest(t, second, jumped))
	sameTest(t, "a key trusted on the Rust host", passed, sshTest(t, second, byRust))
	throughJump := sshPassed(t, second, sshTest(t, second, jumped))
	second.stop()

	third := startSSHHost(t, probeGoHost, s)
	defer third.stop()
	sameTest(t, "the Rust host's trust on Go", passed, sshTest(t, third, byRust))
	sameTest(t, "a jump trusted on the Rust host", throughJump, sshTest(t, third, jumped))
}
