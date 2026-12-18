package hostapi

import (
	"context"
	"testing"
	"time"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/supervise"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// A subscribe resumed from a valid cursor with nothing missed has no message to send. The response
// headers must still arrive at once, so a client that bounds its wait for headers does not take a quiet
// stream for a dead connection.
func TestResumedSubscribeWithNothingMissedGetsHeadersWithoutAMessage(t *testing.T) {
	t.Parallel()
	backend := newFakeBackend()
	err := backend.hub.RegisterEphemeral("things", func(context.Context) ([]byte, error) {
		return []byte(`"state"`), nil
	}, 0)
	if err != nil {
		t.Fatal(err)
	}
	srv := startTestServer(t, shortDir(t), backend)
	client, _ := newTestClient(t, srv.cfg.Socket.Path)
	if _, helloErr := client.Hello(streamCtx(t), helloRequest(hostv1.ClientKind_CLIENT_KIND_TUI, "v1")); helloErr != nil {
		t.Fatal(helloErr)
	}
	first, err := client.Subscribe(streamCtx(t), subscribeRequest("things"))
	if err != nil {
		t.Fatal(err)
	}
	snap := recv(t, first).GetSnapshot()
	if snap == nil {
		t.Fatal("no snapshot")
	}
	resume := connect.NewRequest(&hostv1.SubscribeRequest{
		Topic:  "things",
		Cursor: &hostv1.EventCursor{Topic: "things", IncarnationId: snap.IncarnationId, Sequence: snap.Sequence},
	})
	stream, err := client.Subscribe(streamCtx(t), resume)
	if err != nil {
		t.Fatal(err)
	}
	headers := make(chan struct{})
	supervise.Go(t.Context(), "test.resume-headers", func(context.Context) error {
		_ = stream.ResponseHeader() // Blocks until the response headers arrive.
		close(headers)
		return nil
	})
	wait, cancel := context.WithTimeout(t.Context(), time.Second)
	defer cancel()
	select {
	case <-headers:
	case <-wait.Done():
		t.Fatal("no response headers within 1s of a resumed subscribe with nothing missed")
	}
}
