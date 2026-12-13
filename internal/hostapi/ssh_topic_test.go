package hostapi

import (
	"bytes"
	"encoding/json"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	sshv1 "github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/ssh/v1/sshv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

type sshTopicEvent struct {
	ConfigID    string `json:"config_id"`
	WorkspaceID string `json:"workspace_id"`
}

// nextSSHEvent reads the ssh topic until the next event and returns its type
// and decoded payload; the payload is checked to hold no secret.
func nextSSHEvent(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse]) (string, sshTopicEvent) {
	t.Helper()
	for {
		ev := recv(t, stream).GetEvent()
		if ev == nil {
			continue
		}
		if bytes.Contains(ev.Payload, []byte(testSSHCanary)) {
			t.Fatalf("an ssh event carries the secret: %s", ev.Payload)
		}
		var got sshTopicEvent
		if err := json.Unmarshal(ev.Payload, &got); err != nil {
			t.Fatal(err)
		}
		return ev.Type, got
	}
}

func appHostClient(t *testing.T, sock string) (hostv1connect.HostServiceClient, sshv1connect.SshConfigServiceClient, vaultv1connect.VaultServiceClient) {
	t.Helper()
	host, hc := newTestClient(t, sock)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	return host, sshv1connect.NewSshConfigServiceClient(hc, testBaseURL), vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
}

// An edit made by one client reaches another client as an ssh topic event,
// and that client's next List shows it: save, duplicate, trust and delete.
func TestSSHTopicRefreshesAnotherClientsList(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	hostB, listB, _ := appHostClient(t, v.sockPath)
	_, editA, vaultA := appHostClient(t, v.sockPath)
	ctx := t.Context()
	if _, err := vaultA.Setup(ctx, connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); err != nil {
		t.Fatalf("Setup: %v", err)
	}
	stream, err := hostB.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicSSH}))
	if err != nil {
		t.Fatal(err)
	}
	if recv(t, stream).GetSnapshot() == nil {
		t.Fatal("the first frame of the ssh topic must be its snapshot")
	}
	saved, err := editA.Save(ctx, connect.NewRequest(&sshv1.SaveRequest{Config: sshTestConfig("bastion"), Secret: []byte(testSSHCanary)}))
	if err != nil {
		t.Fatal(err)
	}
	id := saved.Msg.GetConfig().GetId()
	assertSSHEventThenList(t, stream, listB, app.EventSSHSaved, id, 1)

	dup, err := editA.Duplicate(ctx, connect.NewRequest(&sshv1.DuplicateRequest{Id: id}))
	if err != nil {
		t.Fatal(err)
	}
	assertSSHEventThenList(t, stream, listB, app.EventSSHDuplicated, dup.Msg.GetConfig().GetId(), 2)

	if _, err = editA.TrustHostKey(ctx, connect.NewRequest(&sshv1.TrustHostKeyRequest{
		Id: id, Fingerprint: "SHA256:" + "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8S9t0U1v",
	})); err != nil {
		t.Fatal(err)
	}
	assertSSHEventThenList(t, stream, listB, app.EventSSHHostTrusted, id, 2)

	if _, err = editA.Delete(ctx, connect.NewRequest(&sshv1.DeleteRequest{Id: id})); err != nil {
		t.Fatal(err)
	}
	assertSSHEventThenList(t, stream, listB, app.EventSSHDeleted, id, 1)
}

// assertSSHEventThenList waits for the next event, checks its kind and id, and
// checks that the other client's List now holds want configurations.
func assertSSHEventThenList(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse],
	list sshv1connect.SshConfigServiceClient, wantType, wantID string, want int,
) {
	t.Helper()
	typ, ev := nextSSHEvent(t, stream)
	if typ != wantType || ev.ConfigID != wantID {
		t.Fatalf("event = %q %+v, want %q for %s", typ, ev, wantType, wantID)
	}
	out, err := list.List(t.Context(), connect.NewRequest(&sshv1.ListRequest{}))
	if err != nil || len(out.Msg.GetConfigs()) != want {
		t.Fatalf("List after %s = %+v, %v; want %d configurations", wantType, out, err, want)
	}
}

// Only the app client may follow the ssh topic.
func TestSSHTopicRefusesOtherClientKinds(t *testing.T) {
	t.Parallel()
	for _, kind := range []hostv1.ClientKind{
		hostv1.ClientKind_CLIENT_KIND_CLI,
		hostv1.ClientKind_CLIENT_KIND_TUI,
		hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND,
	} {
		t.Run(kind.String(), func(t *testing.T) {
			t.Parallel()
			v := startVendorHost(t, false)
			host, _ := newTestClient(t, v.sockPath)
			if _, err := host.Hello(t.Context(), helloRequest(kind, "v1")); err != nil {
				t.Fatalf("Hello: %v", err)
			}
			stream, err := host.Subscribe(streamCtx(t), connect.NewRequest(&hostv1.SubscribeRequest{Topic: app.TopicSSH}))
			if err == nil {
				stream.Receive()
				err = stream.Err()
			}
			if err == nil {
				t.Fatalf("a %s client followed the ssh topic", kind)
			}
		})
	}
}
