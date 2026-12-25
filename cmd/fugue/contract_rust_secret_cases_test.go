package main

import (
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
)

// SecretService and the secrets topic: a secret stored, replaced, listed and
// removed, and without an unlocked vault who is refused, what is refused and
// what may still be read (FUG-626).

const (
	stepList    = "list"
	secretName  = "api"
	secretTopic = "secrets"
)

func secretCases() []contractCase {
	return []contractCase{
		{name: "a secret is stored, replaced and removed", seed: seedKeyring, run: runSecretLife},
		{name: "secrets while the vault is locked", run: runLockedSecrets},
		{name: "secrets are refused to other clients", run: runSecretsRefusals},
	}
}

// runSecretLife removes its secret at the end: a sealed value is random, so no
// record row may remain to be compared. The journal rows do.
func runSecretLife(h *contractHost) {
	conn, vaultClient := h.vaultClient()
	contractCall(h, "unlock", vaultClient.Unlock, unlockWith(cheapvault.MasterPassword))
	client := secretsv1connect.NewSecretServiceClient(conn.hc, probeBaseURL)
	status := contractCall(h, "status", conn.host.HostStatus, &hostv1.HostStatusRequest{})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: secretTopic})
	h.record(stepFirst, stream.next())

	global := secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_GLOBAL
	put := func(command, value string) *secretsv1.PutSecretRequest {
		return &secretsv1.PutSecretRequest{
			CommandId: command, ScopeKind: global, Name: secretName, Description: "<a & b>", Value: []byte(value),
		}
	}
	stored := contractCall(h, "put", client.PutSecret, put("c1", "value-one-1234"))
	// The recorded times do not show their precision. fugue-hostd answers what
	// it stored, whole milliseconds; the Go host answers updated_at as its
	// clock read it.
	if h.kind == probeRustHost && stored.GetSecret().GetUpdatedAt().GetNanos()%int32(time.Millisecond) != 0 {
		h.t.Fatal("fugue-hostd answers a time finer than it stores")
	}
	h.record("put event", stream.next())
	contractCall(h, "put again", client.PutSecret, put("c1", "value-one-1234"))
	contractCall(h, "the command with another value", client.PutSecret, put("c1", "value-two-1234"))
	contractCall(h, "replace", client.PutSecret, put("c2", "value-two-1234"))
	h.record("replace event", stream.next())
	contractCall(h, stepList, client.ListSecrets, &secretsv1.ListSecretsRequest{})
	held := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: secretTopic})
	h.record("snapshot with a secret", storedTimes(h.t, held.next()))
	held.cancel()

	remove := &secretsv1.DeleteSecretRequest{CommandId: "d1", SecretId: stored.GetSecret().GetSecretId()}
	contractCall(h, "delete", client.DeleteSecret, remove)
	h.record("delete event", stream.next())
	contractCall(h, "delete again", client.DeleteSecret, remove)
	contractCall(h, "delete what is gone", client.DeleteSecret,
		&secretsv1.DeleteSecretRequest{CommandId: "d2", SecretId: remove.SecretId})
	contractCall(h, "list after", client.ListSecrets, &secretsv1.ListSecretsRequest{})

	resumed := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: secretTopic, Cursor: &hostv1.EventCursor{
		Topic: secretTopic, IncarnationId: status.GetIncarnationId(), Sequence: 1,
	}})
	h.record("resumed", resumed.next())
	h.record("resumed again", resumed.next())
	resumed.cancel()
	stream.cancel()
}

// storedTimes checks that each row of a secrets snapshot writes its times as
// Go writes a whole millisecond: the comparison replaces the times, format and
// all.
func storedTimes(t *testing.T, observed any) any {
	t.Helper()
	_, _, raw := snapshotOf(t, observed)
	var rows struct {
		Secrets []struct {
			Created string `json:"created_at"`
			Updated string `json:"updated_at"`
		} `json:"secrets"`
	}
	unmarshalInto(t, raw, &rows)
	if len(rows.Secrets) != 1 {
		t.Fatalf("the secrets snapshot holds %d rows, want 1", len(rows.Secrets))
	}
	for _, text := range []string{rows.Secrets[0].Created, rows.Secrets[0].Updated} {
		at, err := time.Parse(time.RFC3339Nano, text)
		if err != nil || at.UTC().Truncate(time.Millisecond).Format(time.RFC3339Nano) != text {
			t.Fatalf("a secrets snapshot writes the time %q", text)
		}
	}
	return observed
}

func runLockedSecrets(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	client := secretsv1connect.NewSecretServiceClient(conn.hc, probeBaseURL)
	contractCall(h, stepList, client.ListSecrets, &secretsv1.ListSecretsRequest{})
	contractCall(h, "list a workspace", client.ListSecrets, &secretsv1.ListSecretsRequest{
		ScopeKind: secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_WORKSPACE, ScopeId: "w",
	})
	contractCall(h, "list an id without a kind", client.ListSecrets, &secretsv1.ListSecretsRequest{ScopeId: "w"})
	global := secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_GLOBAL
	for _, tc := range []struct {
		step string
		req  *secretsv1.PutSecretRequest
	}{
		{"put", &secretsv1.PutSecretRequest{CommandId: "c1", ScopeKind: global, Name: secretName, Value: []byte("v")}},
		{"put without a kind", &secretsv1.PutSecretRequest{CommandId: "c2", Name: secretName, Value: []byte("v")}},
		{"put an unknown kind", &secretsv1.PutSecretRequest{CommandId: "c3", ScopeKind: 9, Name: secretName, Value: []byte("v")}},
		{"put without a command", &secretsv1.PutSecretRequest{ScopeKind: global, Name: secretName, Value: []byte("v")}},
		{"put a reserved name", &secretsv1.PutSecretRequest{CommandId: "c4", ScopeKind: global, Name: "ssh.key", Value: []byte("v")}},
		{"put nothing", &secretsv1.PutSecretRequest{CommandId: "c5", ScopeKind: global, Name: secretName}},
	} {
		contractCall(h, tc.step, client.PutSecret, tc.req)
	}
	contractCall(h, "delete", client.DeleteSecret, &secretsv1.DeleteSecretRequest{CommandId: "c6", SecretId: "none"})
	contractCall(h, "delete without an id", client.DeleteSecret, &secretsv1.DeleteSecretRequest{CommandId: "c7"})
	stream := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: secretTopic})
	h.record(stepFirst, stream.next())
	stream.cancel()
}

func runSecretsRefusals(h *contractHost) {
	unannounced := secretsv1connect.NewSecretServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unannounced.ListSecrets, &secretsv1.ListSecretsRequest{})
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	client := secretsv1connect.NewSecretServiceClient(conn.hc, probeBaseURL)
	contractCall(h, stepList, client.ListSecrets, &secretsv1.ListSecretsRequest{})
	contractCall(h, "put", client.PutSecret, &secretsv1.PutSecretRequest{
		CommandId: "c1", ScopeKind: secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_GLOBAL, Name: secretName, Value: []byte("v"),
	})
	contractCall(h, "delete", client.DeleteSecret, &secretsv1.DeleteSecretRequest{CommandId: "c2", SecretId: "s"})
}
