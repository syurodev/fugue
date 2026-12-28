package main

import (
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
)

// SecretService and the secrets topic without an unlocked vault: who is
// refused, what is refused and what may still be read (FUG-626).

const (
	stepList    = "list"
	secretName  = "api"
	secretTopic = "secrets"
)

func secretCases() []contractCase {
	return []contractCase{
		{name: "secrets while the vault is locked", run: runLockedSecrets},
	}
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
