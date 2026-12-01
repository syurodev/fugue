// Command fakehost is a throwaway Host API stand-in for the transport spike.
// It serves the real fugue.host.v1 / transcript.v1 / workspace.v1 protobuf
// contracts on a unix socket over h2c with synthetic data.
package main

import (
	"context"
	"flag"
	"fmt"
	"log"
	"math/rand/v2"
	"net"
	"net/http"
	"net/url"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

var (
	socket      = flag.String("socket", "/tmp/fakehost.sock", "unix socket path")
	incarnation = flag.String("incarnation", "spike-inc", "incarnation id (fixed so cursors survive a restart)")
	crashAfter  = flag.Int64("crash-after", 0, "SIGKILL self after this many events sent in total (0 = never)")
	defTick     = flag.Int("tick", 50, "default delta tick in ms")
	defCPS      = flag.Int("cps", 3000, "default chars/s of delta per session")
	defItems    = flag.Int("items", 2000, "default snapshot item count")
)

type connKey struct{}
type connState struct {
	mu      sync.Mutex
	helloed bool
}

var sentEvents atomic.Int64

func stamp() string {
	return "ts:" + strconv.FormatFloat(float64(time.Now().UnixMicro())/1000, 'f', 3, 64)
}

type host struct {
	hostv1connect.UnimplementedHostServiceHandler
}

func gate(ctx context.Context) error {
	st, _ := ctx.Value(connKey{}).(*connState)
	st.mu.Lock()
	defer st.mu.Unlock()
	if !st.helloed {
		return connect.NewError(connect.CodeFailedPrecondition, fmt.Errorf("hello first"))
	}
	return nil
}

func (host) Hello(ctx context.Context, req *connect.Request[hostv1.HelloRequest]) (*connect.Response[hostv1.HelloResponse], error) {
	st, _ := ctx.Value(connKey{}).(*connState)
	if req.Msg.ClientKind != hostv1.ClientKind_CLIENT_KIND_APP {
		return nil, connect.NewError(connect.CodePermissionDenied, fmt.Errorf("client kind"))
	}
	st.mu.Lock()
	st.helloed = true
	st.mu.Unlock()
	return connect.NewResponse(&hostv1.HelloResponse{ApiVersion: "v1", HostVersion: "fake"}), nil
}

type params struct {
	name string
	q    url.Values
}

func parseTopic(topic string) params {
	name, rawq, _ := strings.Cut(topic, "?")
	q, _ := url.ParseQuery(rawq)
	return params{name: name, q: q}
}
func (p params) int(k string, def int) int {
	if v := p.q.Get(k); v != "" {
		n, err := strconv.Atoi(v)
		if err == nil {
			return n
		}
	}
	return def
}

func send(stream *connect.ServerStream[hostv1.SubscribeResponse], r *hostv1.SubscribeResponse) error {
	if err := stream.Send(r); err != nil {
		return err
	}
	if n := sentEvents.Add(1); *crashAfter > 0 && n >= *crashAfter {
		_ = syscall.Kill(os.Getpid(), syscall.SIGKILL)
	}
	return nil
}

func sendEvent(stream *connect.ServerStream[hostv1.SubscribeResponse], seq uint64, typ string, m proto.Message) error {
	b, err := proto.Marshal(m)
	if err != nil {
		return err
	}
	return send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Event{Event: &hostv1.HostEvent{Sequence: seq, Type: typ, Payload: b}}})
}

func (host) Subscribe(ctx context.Context, req *connect.Request[hostv1.SubscribeRequest], stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	if err := gate(ctx); err != nil {
		return err
	}
	p := parseTopic(req.Msg.Topic)
	switch {
	case strings.HasPrefix(p.name, "transcript:"):
		return serveTranscript(ctx, p, stream)
	case p.name == "flood":
		return serveFlood(ctx, p, stream)
	case p.name == "seq":
		return serveSeq(ctx, p, req.Msg.Cursor, stream)
	}
	return connect.NewError(connect.CodeNotFound, fmt.Errorf("unregistered topic"))
}

func serveTranscript(ctx context.Context, p params, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	n := p.int("items", *defItems)
	snap := &transcriptv1.TranscriptSnapshot{Sequence: uint64(n), SessionState: stamp()}
	snap.Items = make([]*transcriptv1.TranscriptDurableItem, 0, n)
	for i := 0; i < n; i++ {
		snap.Items = append(snap.Items, itemFor(i))
	}
	snap.SessionState = stamp()
	b, err := proto.Marshal(snap)
	if err != nil {
		return err
	}
	if err := send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Snapshot{Snapshot: &hostv1.SnapshotEvent{Sequence: uint64(n), State: b, IncarnationId: *incarnation}}}); err != nil {
		return err
	}
	cps, tick, evps := p.int("cps", 0), p.int("tick", *defTick), p.int("evps", 2)
	if cps == 0 {
		return nil
	}
	dur := time.Duration(p.int("dur", 30)) * time.Second
	r := rand.New(rand.NewPCG(uint64(len(p.name)), 1))
	seq := uint64(n)
	cur, text := n, ""
	revision := uint64(1)
	t := time.NewTicker(time.Duration(tick) * time.Millisecond)
	defer t.Stop()
	end := time.After(dur)
	evEvery := time.Second / time.Duration(max(evps, 1))
	lastEv := time.Now()
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-end:
			return send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{End: &hostv1.StreamEnd{}}})
		case <-t.C:
		}
		text += markdown(r, cps*tick/1000)
		seq++
		revision++
		if len(text) > 6000 {
			it := itemFor(cur)
			it.View.Text, it.View.Title, it.Revision = text, stamp(), revision
			it.Kind = transcriptv1.TranscriptKind_TRANSCRIPT_KIND_ASSISTANT_MESSAGE
			ev := &transcriptv1.TranscriptItemEvent{ItemId: it.ItemId, TurnId: it.TurnId, Kind: it.Kind, Sequence: seq, Revision: revision, Metadata: it.Metadata, View: it.View}
			if err := sendEvent(stream, seq, "transcript.item", ev); err != nil {
				return err
			}
			cur++
			text, revision = "", 1
			continue
		}
		d := &transcriptv1.TranscriptDelta{ItemId: fmt.Sprintf("it-%d", cur), BaseRevision: revision, View: &transcriptv1.TranscriptView{Text: text, Title: stamp()}}
		if err := sendEvent(stream, seq, "transcript.delta", d); err != nil {
			return err
		}
		if evps > 0 && time.Since(lastEv) >= evEvery {
			lastEv = time.Now()
			seq++
			it := itemFor(cur + 100000)
			ev := &transcriptv1.TranscriptItemEvent{ItemId: fmt.Sprintf("n-%d", seq), Kind: transcriptv1.TranscriptKind_TRANSCRIPT_KIND_NOTICE, Sequence: seq, Revision: 1, View: &transcriptv1.TranscriptView{Text: it.View.Text[:min(120, len(it.View.Text))], Title: stamp()}}
			if err := sendEvent(stream, seq, "transcript.item", ev); err != nil {
				return err
			}
		}
	}
}

// serveFlood pushes raw JSON-ish payloads as fast as flow control allows.
func serveFlood(ctx context.Context, p params, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	total, chunk := p.int("bytes", 50<<20), p.int("chunk", 32<<10)
	blob := jsonBlob(chunk)
	var seq uint64
	for sent := 0; sent < total; sent += chunk {
		seq++
		if err := ctx.Err(); err != nil {
			return nil
		}
		if err := send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Event{Event: &hostv1.HostEvent{Sequence: seq, Type: "flood.chunk", Payload: blob}}}); err != nil {
			return err
		}
	}
	return send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{End: &hostv1.StreamEnd{}}})
}

// serveSeq is a durable-like topic: event k is a pure function of k, so a
// cursor resumes exactly, even across a host restart (fixed incarnation).
func serveSeq(ctx context.Context, p params, cur *hostv1.EventCursor, stream *connect.ServerStream[hostv1.SubscribeResponse]) error {
	total, rate := uint64(p.int("total", 20000)), p.int("rate", 2000)
	next := uint64(1)
	if cur != nil && cur.IncarnationId == *incarnation {
		next = cur.Sequence + 1
	} else if err := send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Snapshot{Snapshot: &hostv1.SnapshotEvent{Sequence: 0, IncarnationId: *incarnation}}}); err != nil {
		return err
	}
	t := time.NewTicker(10 * time.Millisecond)
	defer t.Stop()
	per := max(rate/100, 1)
	for next <= total {
		select {
		case <-ctx.Done():
			return nil
		case <-t.C:
		}
		for i := 0; i < per && next <= total; i, next = i+1, next+1 {
			pl := []byte(fmt.Sprintf(`{"n":%d,"ts":%q}`, next, stamp()))
			if err := send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_Event{Event: &hostv1.HostEvent{Sequence: next, Type: "seq.tick", Payload: pl}}}); err != nil {
				return err
			}
		}
	}
	return send(stream, &hostv1.SubscribeResponse{Kind: &hostv1.SubscribeResponse_End{End: &hostv1.StreamEnd{}}})
}

type tr struct {
	transcriptv1connect.UnimplementedTranscriptServiceHandler
}

// TranscriptItem answers item_id "blob-<MB>" with a content_json of that many
// (decimal) megabytes.
func (tr) TranscriptItem(ctx context.Context, req *connect.Request[transcriptv1.TranscriptItemRequest]) (*connect.Response[transcriptv1.TranscriptItemResponse], error) {
	if err := gate(ctx); err != nil {
		return nil, err
	}
	mb := 1
	if s, ok := strings.CutPrefix(req.Msg.ItemId, "blob-"); ok {
		mb, _ = strconv.Atoi(s)
	}
	it := itemFor(1)
	return connect.NewResponse(&transcriptv1.TranscriptItemResponse{Item: &transcriptv1.TranscriptDetail{
		Entry:       &transcriptv1.TranscriptEntry{ItemId: req.Msg.ItemId, View: it.View, Kind: it.Kind},
		ContentJson: jsonBlob(mb * 1_000_000),
	}}), nil
}

type ws struct {
	workspacev1connect.UnimplementedWorkspaceServiceHandler
}

func (ws) ReadWorkspaceFile(ctx context.Context, req *connect.Request[workspacev1.ReadWorkspaceFileRequest]) (*connect.Response[workspacev1.ReadWorkspaceFileResponse], error) {
	if err := gate(ctx); err != nil {
		return nil, err
	}
	size := 1 << 20
	if s, ok := strings.CutPrefix(req.Msg.Path, "file-"); ok {
		size, _ = strconv.Atoi(s)
	}
	r := rand.New(rand.NewPCG(3, 3))
	txt := toolOutput(r, size)
	return connect.NewResponse(&workspacev1.ReadWorkspaceFileResponse{Content: txt[:min(size, len(txt))], TotalLines: int64(size / 60), Language: "go"}), nil
}

func newServer() *http.Server {
	mux := http.NewServeMux()
	mux.Handle(hostv1connect.NewHostServiceHandler(host{}))
	mux.Handle(transcriptv1connect.NewTranscriptServiceHandler(tr{}))
	mux.Handle(workspacev1connect.NewWorkspaceServiceHandler(ws{}))
	var protos http.Protocols
	protos.SetHTTP1(true)
	protos.SetHTTP2(true)
	protos.SetUnencryptedHTTP2(true)
	return &http.Server{Handler: mux, Protocols: &protos, ConnContext: func(ctx context.Context, _ net.Conn) context.Context {
		return context.WithValue(ctx, connKey{}, &connState{})
	}}
}

func main() {
	flag.Parse()
	_ = os.Remove(*socket)
	ln, err := net.Listen("unix", *socket)
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println("fakehost listening", *socket)
	log.Fatal(newServer().Serve(ln))
}
