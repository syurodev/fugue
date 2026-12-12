package hostapi

import (
	"bytes"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1/sshv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

const testSSHCanary = "ssh-passphrase-9f3a-correct-horse"

func TestSSHHostAPIDeniesNonAppAndSessionPrincipals(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	for _, tc := range []struct {
		name   string
		client func(t *testing.T) sshv1connect.SshConfigServiceClient
	}{
		{"no hello", func(t *testing.T) sshv1connect.SshConfigServiceClient {
			t.Helper()
			_, hc := newTestClient(t, v.sockPath)
			return sshv1connect.NewSshConfigServiceClient(hc, testBaseURL)
		}},
		{"cli principal", func(t *testing.T) sshv1connect.SshConfigServiceClient {
			t.Helper()
			host, hc := newTestClient(t, v.sockPath)
			if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
				t.Fatalf("Hello cli: %v", err)
			}
			return sshv1connect.NewSshConfigServiceClient(hc, testBaseURL)
		}},
		{"session", func(t *testing.T) sshv1connect.SshConfigServiceClient {
			t.Helper()
			wsID := v.workspaceWithRoot(t, t.TempDir())
			_ = v.readySession(t, "ssh-deny-1", wsID, "")
			tokens := sessionTokens(t, 1)
			_, sessHTTP, err := attachSession(t, v.sockPath, tokens[0])
			if err != nil {
				t.Fatal(err)
			}
			return sshv1connect.NewSshConfigServiceClient(sessHTTP, testBaseURL)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			assertAllSSHRPCsDenied(t, tc.client(t))
		})
	}
}

func assertAllSSHRPCsDenied(t *testing.T, c sshv1connect.SshConfigServiceClient) {
	t.Helper()
	ctx := t.Context()
	_, err := c.List(ctx, connect.NewRequest(&sshv1.ListRequest{}))
	assertDenied(t, "List", err)
	_, err = c.Get(ctx, connect.NewRequest(&sshv1.GetRequest{Id: "x"}))
	assertDenied(t, "Get", err)
	_, err = c.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: &sshv1.SshConfig{}}))
	assertDenied(t, "Save", err)
	_, err = c.Delete(ctx, connect.NewRequest(&sshv1.DeleteRequest{Id: "x"}))
	assertDenied(t, "Delete", err)
	_, err = c.Duplicate(ctx, connect.NewRequest(&sshv1.DuplicateRequest{Id: "x"}))
	assertDenied(t, "Duplicate", err)
	_, err = c.ImportCandidates(ctx, connect.NewRequest(&sshv1.ImportCandidatesRequest{}))
	assertDenied(t, "ImportCandidates", err)
}

func assertDenied(t *testing.T, rpc string, err error) {
	t.Helper()
	if err == nil {
		t.Fatalf("%s allowed an unauthorized principal", rpc)
	}
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
}

func sshTestConfig(name string) *sshv1.SshConfig {
	return &sshv1.SshConfig{
		Name: name, Host: "bastion.example.internal", Port: 2222, User: "deploy",
		Auth: sshv1.SshAuth_SSH_AUTH_KEY_FILE, KeyPath: "~/.ssh/id_ed25519",
		SaveMode: sshv1.SshSaveMode_SSH_SAVE_MODE_FOREVER, ScopeKind: sshv1.SshScopeKind_SSH_SCOPE_KIND_GLOBAL,
	}
}

// SSH-E01 over the wire: a secret goes in, only has_secret comes out, and it
// lands in the secret store; a locked vault shows only id, name and scope.
func TestSSHHostAPIRoundTripNeverReturnsSecret(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	c := sshv1connect.NewSshConfigServiceClient(hc, testBaseURL)
	vc := vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
	ctx := t.Context()

	// Locked vault: Save fails closed.
	_, err := c.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: sshTestConfig("early")}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
	if _, setupErr := vc.Setup(ctx, connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); setupErr != nil {
		t.Fatalf("Setup: %v", setupErr)
	}
	assertSSHSaveAndReads(t, c, secretsv1connect.NewSecretServiceClient(hc, testBaseURL))

	// Typed errors keep their transport code.
	_, err = c.Get(ctx, connect.NewRequest(&sshv1.GetRequest{Id: "missing"}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.SSHNotFound)
	_, err = c.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: sshTestConfig("bastion")}))
	assertConnectCode(t, err, connect.CodeAlreadyExists, errcode.SSHNameTaken)
	bad := sshTestConfig("bad")
	bad.Host = "-oProxyCommand=x"
	_, err = c.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: bad}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.SSHInvalidConfig)

	if _, lockErr := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); lockErr != nil {
		t.Fatalf("Lock: %v", lockErr)
	}
	locked, err := c.List(ctx, connect.NewRequest(&sshv1.ListRequest{}))
	if err != nil || !locked.Msg.GetDetailsWithheld() || len(locked.Msg.GetConfigs()) != 2 {
		t.Fatalf("locked List = %+v, %v", locked, err)
	}
	for _, cfg := range locked.Msg.GetConfigs() {
		want := &sshv1.SshConfig{Id: cfg.GetId(), Name: cfg.GetName(), ScopeKind: sshv1.SshScopeKind_SSH_SCOPE_KIND_GLOBAL}
		if !proto.Equal(cfg, want) {
			t.Fatalf("locked entry = %+v, want only id, name and scope", cfg)
		}
	}
}

// assertSSHSaveAndReads saves with a secret, reads it back every way, checks
// no response carries the secret and that it sits in the secret store.
func assertSSHSaveAndReads(t *testing.T, c sshv1connect.SshConfigServiceClient, sc secretsv1connect.SecretServiceClient) string {
	t.Helper()
	ctx := t.Context()
	saved, err := c.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: sshTestConfig("bastion"), Secret: []byte(testSSHCanary)}))
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	id := saved.Msg.GetConfig().GetId()
	if id == "" || !saved.Msg.GetConfig().GetHasSecret() || saved.Msg.GetConfig().GetPort() != 2222 {
		t.Fatalf("Save response = %+v", saved.Msg)
	}
	got, err := c.Get(ctx, connect.NewRequest(&sshv1.GetRequest{Id: id}))
	if err != nil {
		t.Fatal(err)
	}
	assertSSHListAndDuplicate(t, c, id, saved.Msg, got.Msg)
	stored, err := sc.ListSecrets(ctx, connect.NewRequest(&secretsv1.ListSecretsRequest{}))
	// FUG-298: the Forever secret is an internal record, absent from the Secrets screen.
	if err != nil || len(stored.Msg.GetSecrets()) != 0 {
		t.Fatalf("ListSecrets shows an SSH record: %+v, %v", stored, err)
	}
	return id
}

func assertNoSecretOnTheWire(t *testing.T, msgs ...proto.Message) {
	t.Helper()
	for _, m := range msgs {
		raw, err := proto.Marshal(m)
		if err != nil || bytes.Contains(raw, []byte(testSSHCanary)) {
			t.Fatalf("a response carries the secret: %v", err)
		}
	}
}

func assertSSHListAndDuplicate(t *testing.T, c sshv1connect.SshConfigServiceClient, id string, seen ...proto.Message) {
	t.Helper()
	ctx := t.Context()
	list, err := c.List(ctx, connect.NewRequest(&sshv1.ListRequest{}))
	if err != nil || len(list.Msg.GetConfigs()) != 1 || list.Msg.GetDetailsWithheld() {
		t.Fatalf("List = %+v, %v", list, err)
	}
	dup, err := c.Duplicate(ctx, connect.NewRequest(&sshv1.DuplicateRequest{Id: id}))
	if err != nil || dup.Msg.GetConfig().GetHasSecret() {
		t.Fatalf("Duplicate = %+v, %v; has_secret must be false", dup, err)
	}
	assertNoSecretOnTheWire(t, append(seen, list.Msg, dup.Msg)...)
}
