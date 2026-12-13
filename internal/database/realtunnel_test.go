package database

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/pem"
	"net"
	"strconv"
	"testing"

	"golang.org/x/crypto/ssh"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/sshconn"
	"github.com/syurodev/fugue/internal/testutil/sshfake"
)

// realTunnel is the Tunnels of the Database module over the real sshconn
// service and a real (fake) SSH server on loopback: what the app composes.
type realTunnel struct {
	svc      *sshconn.Service
	srv      *sshfake.Server
	configID string
}

// noSecrets is the SSH secret port of a key file that has no passphrase: the
// SSH service never needs it.
type noSecrets struct{}

func (noSecrets) PutSecret(context.Context, sshconn.Scope, string, []byte) (string, error) {
	return "", errcode.New(errcode.Unavailable, "no secret store in this test")
}

func (noSecrets) DeleteSecret(context.Context, string) error { return nil }

func (noSecrets) ReadSecret(context.Context, string) ([]byte, error) {
	return nil, errcode.New(errcode.StoreRecordNotFound, "no secret store in this test")
}

func (r *realTunnel) ConfigScope(ctx context.Context, id, workspaceID string) (Scope, error) {
	c, err := r.svc.Get(ctx, id, workspaceID)
	if err != nil {
		return Scope{}, errcode.Wrap(errcode.CodeOf(err), "get ssh configuration", err)
	}
	return Scope{Kind: ScopeKind(c.Scope.Kind), WorkspaceID: c.Scope.WorkspaceID}, nil
}

func (r *realTunnel) Forward(ctx context.Context, id, workspaceID, host string, port int) (string, func(), error) {
	addr, release, err := r.svc.Forward(ctx, id, workspaceID, host, port)
	if err != nil {
		return "", nil, errcode.Wrap(errcode.CodeOf(err), "forward", err)
	}
	return addr, release, nil
}

// newRealTunnel starts the SSH server and an sshconn service over the fixture's
// database and vault, with a trusted host key and a key file.
func newRealTunnel(t *testing.T, f *fixture) *realTunnel {
	t.Helper()
	hostKey := sshfake.NewHostSigner(t)
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	signer, err := ssh.NewSignerFromKey(priv)
	if err != nil {
		t.Fatal(err)
	}
	block, err := ssh.MarshalPrivateKey(priv, "")
	if err != nil || len(pub) == 0 {
		t.Fatal(err)
	}
	keyPath := writeFile(t, t.TempDir(), "id_ed25519", pem.EncodeToMemory(block))
	srv := sshfake.Start(t, hostKey, sshfake.Authorizing(signer))
	svc, err := sshconn.New(&sshconn.Options{
		DB: f.db, Vault: f.vault, Secrets: noSecrets{}, Clock: f.clk, IDs: ids.NewSequence("ssh-"), Home: t.TempDir(), LocalUser: "tester",
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(svc.Close)
	cfg, err := svc.Save(t.Context(), &sshconn.SaveInput{Config: sshconn.Config{
		Name: "bastion", Host: sshfake.Loopback, Port: srv.Port, User: "deploy", Auth: sshconn.AuthKeyFile, KeyPath: keyPath,
		SaveMode: sshconn.SaveNever, Scope: sshconn.Scope{Kind: sshconn.ScopeGlobal},
	}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err = svc.TrustHostKey(t.Context(), cfg.ID, "", ssh.FingerprintSHA256(hostKey.PublicKey())); err != nil {
		t.Fatal(err)
	}
	return &realTunnel{svc: svc, srv: srv, configID: cfg.ID}
}

// useRealTunnel makes the fixture's service tunnel through a real SSH server.
func (f *fixture) useRealTunnel() *realTunnel {
	f.t.Helper()
	rt := newRealTunnel(f.t, f)
	f.opts.Tunnels, f.opts.Net = rt, nil
	f.svc = f.build()
	return rt
}

// DB-E02 through the real SSH tunnel (sshconn Forward over a real SSH server):
// verify-full checks the database host's name, which the tunnel does not carry,
// not the loopback port it dials.
func TestDBE02VerifyFullThroughTheRealSSHTunnelChecksTheRealHost(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	rt := f.useRealTunnel()
	p := newPKI(t, testHost)
	stub := startMySQLStub(t, &mysqlStub{tlsConfig: p.serverConfig(false)})
	portText := stubPort(t, stub.addr())
	for _, host := range []string{testHost, testOtherHost} {
		rt.srv.Alias(host, sshfake.Loopback)
	}
	connect := func(host string) error {
		c := sslConn(SSLVerifyFull, p)
		c.Host, c.Port, c.SSHConfigID = host, portText, rt.configID
		tlsCfg, err := f.svc.tlsConfig(c, nil)
		if err != nil {
			t.Fatal(err)
		}
		tgt, err := f.svc.forward(t.Context(), c, "", 1)
		if err != nil {
			t.Fatalf("forward: %v", err)
		}
		defer tgt.closeTunnel()
		spec := mysqlSpec(tgt.addr)
		spec.TLS = tlsCfg
		return mysqlConnectOnly(t, spec)
	}
	if err := connect(testHost); err != nil {
		t.Fatalf("verify-full against the real host through the tunnel: %v", err)
	}
	err := connect(testOtherHost)
	if err == nil {
		t.Fatal("verify-full accepted a certificate for another host through the tunnel")
	}
	wantCode(t, err, errcode.DatabaseTLSFailed)
	if rt.srv.ChannelOpens.Load() < 2 {
		t.Fatalf("%d channels opened: the connections did not go through the SSH server", rt.srv.ChannelOpens.Load())
	}
}

func stubPort(t *testing.T, addr string) int {
	t.Helper()
	_, text, err := net.SplitHostPort(addr)
	if err != nil {
		t.Fatal(err)
	}
	port, err := strconv.Atoi(text)
	if err != nil {
		t.Fatal(err)
	}
	return port
}
