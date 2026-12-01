package hostapi

import (
	"bytes"
	"context"
	"sync"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

const testLimitTopic = "limit-topic"

func helloLimitClient(t *testing.T, client hostv1connect.HostServiceClient) {
	t.Helper()
	if _, err := client.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatalf("Hello: %v", err)
	}
}

func subscribeAndReadSnapshot(t *testing.T, ctx context.Context, client hostv1connect.HostServiceClient, topic string) *connect.ServerStreamForClient[hostv1.SubscribeResponse] {
	t.Helper()
	stream, err := client.Subscribe(ctx, connect.NewRequest(&hostv1.SubscribeRequest{Topic: topic}))
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	if !stream.Receive() {
		t.Fatalf("expected snapshot frame, got err=%v", stream.Err())
	}
	if stream.Msg().GetSnapshot() == nil {
		t.Fatalf("expected Snapshot event, got %+v", stream.Msg())
	}
	return stream
}

func incompressibleBytes(n int) []byte {
	out := make([]byte, n)
	var x uint32 = 0x12345678
	for i := range out {
		x = x*1664525 + 1013904223
		out[i] = byte(x >> 24)
	}
	return out
}

func closeLimitStream(t *testing.T, stream *connect.ServerStreamForClient[hostv1.SubscribeResponse]) {
	t.Helper()
	t.Cleanup(func() {
		if err := stream.Close(); err != nil {
			t.Logf("close stream: %v", err)
		}
	})
}

func TestHAE15SubscribeSendMaxBytesOversizedSnapshot(t *testing.T) {
	t.Parallel()
	backend := newFakeBackend()
	oversized := incompressibleBytes(subscribeSendMaxBytes + 1024)
	if err := backend.hub.RegisterEphemeral(testLimitTopic, func(_ context.Context) ([]byte, error) {
		return oversized, nil
	}, 16); err != nil {
		t.Fatalf("RegisterEphemeral: %v", err)
	}
	srv := startTestServer(t, shortDir(t), backend)
	client, _ := newTestClient(t, srv.cfg.Socket.Path)
	helloLimitClient(t, client)

	stream, err := client.Subscribe(t.Context(), connect.NewRequest(&hostv1.SubscribeRequest{Topic: testLimitTopic}))
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	closeLimitStream(t, stream)
	if stream.Receive() {
		t.Fatal("expected oversized snapshot to fail")
	}
	if got := connect.CodeOf(stream.Err()); got != connect.CodeResourceExhausted {
		t.Fatalf("connect.CodeOf(err) = %v, want %v (err=%v)", got, connect.CodeResourceExhausted, stream.Err())
	}
}

func TestHAE15SubscribeSendMaxBytesOversizedEventAndUnderLimit(t *testing.T) {
	t.Parallel()
	backend := newFakeBackend()
	if err := backend.hub.RegisterEphemeral(testLimitTopic, func(_ context.Context) ([]byte, error) {
		return []byte("{}"), nil
	}, 16); err != nil {
		t.Fatalf("RegisterEphemeral: %v", err)
	}
	srv := startTestServer(t, shortDir(t), backend)
	client, _ := newTestClient(t, srv.cfg.Socket.Path)
	helloLimitClient(t, client)

	stream := subscribeAndReadSnapshot(t, t.Context(), client, testLimitTopic)
	closeLimitStream(t, stream)

	if _, err := backend.hub.Publish(testLimitTopic, app.Event{Type: "ok", Payload: bytes.Repeat([]byte("b"), 1<<20)}); err != nil {
		t.Fatalf("Publish under limit: %v", err)
	}
	if !stream.Receive() || stream.Msg().GetEvent().GetType() != "ok" {
		t.Fatalf("expected under-limit event, got msg=%+v err=%v", stream.Msg(), stream.Err())
	}

	if _, err := backend.hub.Publish(testLimitTopic, app.Event{Type: "big", Payload: incompressibleBytes(subscribeSendMaxBytes + 1024)}); err != nil {
		t.Fatalf("Publish oversized: %v", err)
	}
	if stream.Receive() {
		t.Fatal("expected oversized event to fail")
	}
	if got := connect.CodeOf(stream.Err()); got != connect.CodeResourceExhausted {
		t.Fatalf("connect.CodeOf(err) = %v, want %v (err=%v)", got, connect.CodeResourceExhausted, stream.Err())
	}
}

func TestHAE15BlockedStreamSendDoesNotHoldHubOrTranscriptLocks(t *testing.T) {
	t.Parallel()
	backend := newFakeBackend()
	var snapshotMu sync.Mutex
	if err := backend.hub.RegisterEphemeral(testLimitTopic, func(_ context.Context) ([]byte, error) {
		snapshotMu.Lock()
		defer snapshotMu.Unlock()
		return []byte("{}"), nil
	}, 64); err != nil {
		t.Fatalf("RegisterEphemeral: %v", err)
	}
	srv := startTestServer(t, shortDir(t), backend)

	slowCtx, slowCancel := context.WithCancel(t.Context())
	defer slowCancel()
	slowClient, _ := newTestClient(t, srv.cfg.Socket.Path)
	helloLimitClient(t, slowClient)
	slowStream := subscribeAndReadSnapshot(t, slowCtx, slowClient, testLimitTopic)
	closeLimitStream(t, slowStream)

	chunk := bytes.Repeat([]byte("x"), 64*1024)
	for range 40 {
		if _, err := backend.hub.Publish(testLimitTopic, app.Event{Type: "burst", Payload: chunk}); err != nil {
			t.Fatalf("Publish burst: %v", err)
		}
	}

	fastClient, _ := newTestClient(t, srv.cfg.Socket.Path)
	helloLimitClient(t, fastClient)
	fastStream := subscribeAndReadSnapshot(t, t.Context(), fastClient, testLimitTopic)
	closeLimitStream(t, fastStream)

	if _, err := backend.hub.Publish(testLimitTopic, app.Event{Type: "fresh-after-stall", Payload: []byte("ok")}); err != nil {
		t.Fatalf("Publish fresh-after-stall: %v", err)
	}
	if !fastStream.Receive() || fastStream.Msg().GetEvent().GetType() != "fresh-after-stall" {
		t.Fatalf("expected fresh-after-stall event, got msg=%+v err=%v", fastStream.Msg(), fastStream.Err())
	}
}
