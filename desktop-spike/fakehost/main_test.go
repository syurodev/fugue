package main

import (
	"context"
	"net"
	"net/http"
	"path/filepath"
	"testing"

	"connectrpc.com/connect"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
)

func startFake(t *testing.T) *http.Client {
	t.Helper()
	sock := filepath.Join(t.TempDir(), "f.sock")
	ln, err := net.Listen("unix", sock)
	if err != nil {
		t.Fatal(err)
	}
	srv := newServer()
	go func() { _ = srv.Serve(ln) }()
	t.Cleanup(func() { _ = srv.Close() })
	var protos http.Protocols
	protos.SetUnencryptedHTTP2(true)
	return &http.Client{Transport: &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", sock)
		},
		Protocols:       &protos,
		MaxConnsPerHost: 1,
	}}
}

func TestHelloIsRequiredAndKindMustBeApp(t *testing.T) {
	hc := startFake(t)
	h := hostv1connect.NewHostServiceClient(hc, "http://fugue")
	stream, err := h.Subscribe(context.Background(), connect.NewRequest(&hostv1.SubscribeRequest{Topic: "seq?total=1"}))
	if err == nil {
		stream.Receive()
		err = stream.Err()
	}
	if connect.CodeOf(err) != connect.CodeFailedPrecondition {
		t.Fatalf("subscribe before hello = %v, want failed_precondition", err)
	}
	_, err = h.Hello(context.Background(), connect.NewRequest(&hostv1.HelloRequest{ClientKind: hostv1.ClientKind_CLIENT_KIND_CLI}))
	if connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("hello as cli = %v, want permission_denied", err)
	}
}

func TestSeqTopicResumesExactlyFromCursor(t *testing.T) {
	hc := startFake(t)
	h := hostv1connect.NewHostServiceClient(hc, "http://fugue")
	if _, err := h.Hello(context.Background(), connect.NewRequest(&hostv1.HelloRequest{ClientKind: hostv1.ClientKind_CLIENT_KIND_APP})); err != nil {
		t.Fatal(err)
	}
	stream, err := h.Subscribe(context.Background(), connect.NewRequest(&hostv1.SubscribeRequest{
		Topic:  "seq?total=50&rate=5000",
		Cursor: &hostv1.EventCursor{IncarnationId: *incarnation, Sequence: 40},
	}))
	if err != nil {
		t.Fatal(err)
	}
	want := uint64(41)
	for stream.Receive() {
		ev := stream.Msg().GetEvent()
		if ev == nil {
			continue
		}
		if ev.Sequence != want {
			t.Fatalf("sequence %d, want %d", ev.Sequence, want)
		}
		want++
	}
	if want != 51 {
		t.Fatalf("stopped at %d, want 51", want)
	}
}

func TestTranscriptItemBlobSize(t *testing.T) {
	hc := startFake(t)
	h := hostv1connect.NewHostServiceClient(hc, "http://fugue")
	tc := transcriptv1connect.NewTranscriptServiceClient(hc, "http://fugue")
	if _, err := h.Hello(context.Background(), connect.NewRequest(&hostv1.HelloRequest{ClientKind: hostv1.ClientKind_CLIENT_KIND_APP})); err != nil {
		t.Fatal(err)
	}
	res, err := tc.TranscriptItem(context.Background(), connect.NewRequest(&transcriptv1.TranscriptItemRequest{ItemId: "blob-2"}))
	if err != nil {
		t.Fatal(err)
	}
	if n := len(res.Msg.Item.ContentJson); n < 1_999_000 || n > 2_001_000 {
		t.Fatalf("content_json %d bytes, want about 2 MB", n)
	}
}
