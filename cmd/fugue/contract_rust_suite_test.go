package main

import (
	"context"
	"net/http"
	"path/filepath"
	"strconv"
	"testing"
	"time"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/hostapi"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

// The shared contract suite (FUG-615): the same requests against the Go host
// and fugue-hostd, comparing responses, errors, events and stored rows.
//
// A service ticket adds contractCase values and lists them in contractCases.
// A case drives one host: it opens connections with connect or join, builds
// the service's generated client on conn.hc, and records each step with
// contractCall (unary), contractOpen (server stream) or record (anything
// else). The runner starts both hosts, runs the case on each, records the rows
// that changed and compares.
//
// The volatile values are the list in volatile.field. A service whose rows or
// answers carry other ids or times must extend it, with a self-test.

// contractCase is one scenario of the contract.
type contractCase struct {
	name string
	// hostConfig is the config.toml of the scratch Fugue home.
	hostConfig string
	// deepDataDir puts the socket in the runtime directory.
	deepDataDir bool
	// build makes what the case needs beside the host, outside its time.
	build func(t *testing.T)
	// seed writes to the data directory before the host starts.
	seed func(t *testing.T, dataDir string)
	run  func(h *contractHost)
	gaps []contractGap
	// stored reads the vendor tables as the Go store opens them. Their payloads
	// are sealed with random keys and nonces, so such a case compares this view
	// and leaves the raw vendor rows out.
	stored func(t *testing.T, dataDir string) any
	// sealed names, by prefix, further tables that stored reads instead.
	sealed []string
}

func contractCases() []contractCase {
	var cases []contractCase
	cases = append(cases, helloCases()...)
	cases = append(cases, lifecycleCases()...)
	cases = append(cases, subscribeCases()...)
	cases = append(cases, vaultCases()...)
	cases = append(cases, secretCases()...)
	cases = append(cases, sshCases()...)
	cases = append(cases, accountCases()...)
	cases = append(cases, transcriptCases()...)
	cases = append(cases, heavySlotCases()...)
	cases = append(cases, exclusiveCases()...)
	cases = append(cases, clientCases()...)
	cases = append(cases, workspaceCases()...)
	cases = append(cases, appstateCases()...)
	cases = append(cases, vendorCases()...)
	cases = append(cases, composerCases()...)
	cases = append(cases, checkoutCases()...)
	cases = append(cases, approvalCases()...)
	cases = append(cases, memoryCases()...)
	cases = append(cases, memoryToolCases()...)
	cases = append(cases, databaseCases()...)
	cases = append(cases, workitemCases()...)
	cases = append(cases, workitemSessionCases()...)
	return append(cases, processCases()...)
}

// The rows a host changed while it started, and while the case ran.
const stepStartupRows, stepCaseRows = "startup rows", "case rows"

// contractHost is a running host of one case.
type contractHost struct {
	t       *testing.T
	kind    string
	proc    *proc
	dataDir string
	// socket is where host.json says the host listens.
	socket  string
	scratch scratch
	// context ends when the case has run out of time.
	context  func() context.Context
	values   volatile
	seen     []observation
	conns    int
	stopping bool
	ended    bool
}

func TestHostServiceContractParity(t *testing.T) {
	t.Parallel()
	for _, c := range contractCases() {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			seen := map[string][]observation{}
			for _, kind := range []string{probeGoHost, probeRustHost} {
				t.Run(kind, func(t *testing.T) { seen[kind] = runContractCase(t, kind, &c) })
			}
			if t.Failed() {
				return
			}
			for _, problem := range contractDiff(seen[probeGoHost], seen[probeRustHost], c.gaps) {
				t.Error(problem)
			}
		})
	}
}

// runContractCase runs c on a fresh host of kind and returns what it showed.
func runContractCase(t *testing.T, kind string, c *contractCase) []observation {
	t.Helper()
	// The build is not part of the time a case has.
	coreBinary(t, "fugue-hostd")
	if c.build != nil {
		c.build(t)
	}
	ctx, cancel := context.WithTimeout(t.Context(), testutil.HangTimeout)
	defer cancel()
	s := newScratch(t, kind, c.hostConfig)
	if c.deepDataDir {
		s.deepDataDir(t)
	}
	if c.seed != nil {
		c.seed(t, s.dataDir)
	}
	version := hostVersion(t, kind)
	seeded := storedRows(t, s.dataDir)
	since := testutil.OSClock().Now().Truncate(time.Second)
	h := &contractHost{t: t, kind: kind, proc: spawnHost(t, kind, s), dataDir: s.dataDir, scratch: s, context: func() context.Context { return ctx }}
	h.socket = awaitServing(t, h.proc, h.dataDir).SocketPath
	inDataDir := filepath.Join(h.dataDir, hostapi.SocketFileName)
	h.values = volatile{pid: h.proc.cmd.Process.Pid, socket: inDataDir, version: version, since: since}
	served := storedRows(t, h.dataDir)
	c.run(h)
	h.stop()
	after := storedRows(t, h.dataDir)
	if c.stored != nil {
		dropSealedRows(served, after, c.sealed...)
		h.record("stored sessions", c.stored(t, h.dataDir))
	}
	h.record(stepCaseRows, comparedChanges(kind, rowChanges(t, served, after)))
	// Recorded last, so that what the case showed numbers the incarnation.
	h.record(stepStartupRows, comparedChanges(kind, rowChanges(t, seeded, served)))
	return h.seen
}

// record notes what a step showed. Step names are unique within a case.
func (h *contractHost) record(step string, value any) {
	h.t.Helper()
	for _, o := range h.seen {
		if o.Step == step {
			h.t.Fatalf("the step %q is recorded twice", step)
		}
	}
	h.seen = append(h.seen, observation{Step: step, Value: h.values.normalise("", decoded(h.t, value))})
}

// bounded fails the case when it ran out of time: two hosts that both hang
// would otherwise agree.
func (h *contractHost) bounded() {
	h.t.Helper()
	if err := h.context().Err(); err != nil {
		h.t.Fatalf("the %s host did not answer in time: %v", h.kind, err)
	}
}

// contractConn is one connection to the host.
type contractConn struct {
	hc   *http.Client
	host hostv1connect.HostServiceClient
}

// connect opens a connection that has said nothing yet.
func (h *contractHost) connect() *contractConn {
	h.t.Helper()
	hc := probeHTTP(h.t, h.socket)
	return &contractConn{hc: hc, host: hostv1connect.NewHostServiceClient(hc, probeBaseURL)}
}

// join opens a connection and says hello as kind, which must work; the hello
// is recorded.
func (h *contractHost) join(kind hostv1.ClientKind) *contractConn {
	h.t.Helper()
	conn := h.connect()
	h.conns++
	step := "join " + kind.String() + " " + strconv.Itoa(h.conns)
	if res := contractCall(h, step, conn.host.Hello, helloAs(kind, "v1")); res == nil {
		h.t.Fatalf("%s: the %s host refused: %v", step, h.kind, h.seen[len(h.seen)-1].Value)
	}
	return conn
}

func helloAs(kind hostv1.ClientKind, versions ...string) *hostv1.HelloRequest {
	return &hostv1.HelloRequest{
		ClientName: "contract-test", ClientVersion: "0.0.0", ClientKind: kind, SupportedApiVersions: versions,
	}
}

// contractCall makes a unary call and records its answer. It returns the
// response, or nil after a refusal.
func contractCall[Req, Res any](
	h *contractHost, step string,
	call func(context.Context, *connect.Request[Req]) (*connect.Response[Res], error), msg *Req,
) *Res {
	h.t.Helper()
	res, err := call(h.context(), connect.NewRequest(msg))
	h.bounded()
	if err != nil {
		h.record(step, refusal(h.t, err))
		return nil
	}
	m, ok := any(res.Msg).(proto.Message)
	if !ok {
		h.t.Fatalf("%s: %T is not a message", step, res.Msg)
	}
	h.record(step, answer(h.t, m))
	return res.Msg
}

// streamItem is what a server stream gave: a message, or how it ended.
type streamItem struct {
	message proto.Message
	err     error
}

// contractStream is an open server stream. It is read by a task of its own,
// because a host may answer the call only with its first message.
type contractStream struct {
	h      *contractHost
	items  chan streamItem
	cancel context.CancelFunc
}

func contractOpen[Req, Res any](
	h *contractHost,
	call func(context.Context, *connect.Request[Req]) (*connect.ServerStreamForClient[Res], error), msg *Req,
) *contractStream {
	h.t.Helper()
	ctx, cancel := context.WithCancel(h.context())
	s := &contractStream{h: h, items: make(chan streamItem), cancel: cancel}
	send := func(item streamItem) bool {
		select {
		case s.items <- item:
			return true
		case <-ctx.Done():
			return false
		}
	}
	task := supervise.Go(ctx, "test.contract-stream", func(context.Context) error {
		defer close(s.items)
		stream, err := call(ctx, connect.NewRequest(msg))
		if err != nil {
			send(streamItem{err: err})
			return nil
		}
		defer contractCloseQuietly(stream)
		for stream.Receive() {
			m, ok := any(stream.Msg()).(proto.Message)
			// Receive reuses no message, so each may be kept.
			if !ok || !send(streamItem{message: m}) {
				return nil
			}
		}
		send(streamItem{err: stream.Err()})
		return nil
	})
	h.t.Cleanup(func() {
		cancel()
		testutil.Await(h.t, task.Done())
	})
	return s
}

func (s *contractStream) view(item streamItem) any {
	s.h.t.Helper()
	s.h.bounded()
	switch {
	case item.message != nil:
		return answer(s.h.t, item.message)
	case item.err != nil:
		return refusal(s.h.t, item.err)
	default:
		return map[string]any{fieldEnd: "clean"}
	}
}

// next is what the stream gives next.
func (s *contractStream) next() any {
	s.h.t.Helper()
	item, open := <-s.items
	if !open {
		s.h.bounded()
		s.h.t.Fatal("the stream has already ended")
	}
	return s.view(item)
}

// rest is everything the stream gives until it ends, in order.
func (s *contractStream) rest() []any {
	s.h.t.Helper()
	out := []any{}
	for item := range s.items {
		out = append(out, s.view(item))
	}
	s.h.bounded()
	return out
}

// quietFor is how long a stream that should wait is watched. No host signals
// that it queued a request, so an answer is looked for, not awaited: a host
// that answers later than this reads as waiting.
const quietFor = time.Second

// unprompted is what the stream gives by itself within quietFor, or "waiting".
func (s *contractStream) unprompted() any {
	s.h.t.Helper()
	ctx, cancel := context.WithTimeout(s.h.context(), quietFor)
	defer cancel()
	select {
	case item := <-s.items:
		return s.view(item)
	case <-ctx.Done():
		s.h.bounded()
		return "waiting"
	}
}
