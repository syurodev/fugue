package main

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"context"
	"encoding/base64"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/encoding/protowire"
	"google.golang.org/protobuf/types/known/emptypb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	probeChurnCycles  = 1000
	probeChurnClients = 64
	// Longer than the grace a drained connection with nothing in flight is given.
	probeDrainedUnaryMillis = 2500
)

func TestRustRPCTransport(t *testing.T) {
	t.Parallel()
	bin := coreBinary(t, "examples", "rpc_probe")
	t.Run("message limits match Go", func(t *testing.T) {
		t.Parallel()
		assertProbeMessageLimits(t, bin)
	})
	t.Run("compression matches Go", func(t *testing.T) {
		t.Parallel()
		assertProbeCompression(t, bin)
	})
	t.Run("stream send cap matches Go", func(t *testing.T) {
		t.Parallel()
		assertProbeSendCap(t, bin)
	})
	t.Run("unread streams cost one message each", func(t *testing.T) {
		t.Parallel()
		assertProbeUnreadStreams(t, bin)
	})
	t.Run("connection bounds", func(t *testing.T) {
		t.Parallel()
		assertProbeBounds(t, bin)
	})
	t.Run("http/1.1 head bound", func(t *testing.T) {
		t.Parallel()
		assertProbeHeadBound(t, bin)
	})
	t.Run("churn leaks nothing", func(t *testing.T) {
		t.Parallel()
		assertProbeChurn(t, bin)
	})
	t.Run("drain", func(t *testing.T) {
		t.Parallel()
		assertProbeDrain(t, bin)
	})
	t.Run("ends with its harness", func(t *testing.T) {
		t.Parallel()
		assertProbeEndsWithItsHarness(t, bin)
	})
}

// A test binary that times out or is killed runs no cleanup: the closed pipe is all the probe gets.
func assertProbeEndsWithItsHarness(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	if err := probe.stdin.Close(); err != nil {
		t.Fatalf("close stdin: %v", err)
	}
	if err := testutil.Await(t, probe.done); err != nil {
		t.Fatalf("rpc_probe after its stdin closed: %v", err)
	}
}

// protoBytesOfSize is an encoded BytesValue of exactly size bytes. The tag takes
// one byte and the length four for every size used here (2 MiB to 256 MiB).
func protoBytesOfSize(size int) []byte {
	return protowire.AppendBytes(protowire.AppendTag(nil, 1, protowire.BytesType), make([]byte, size-5))
}

// jsonBytesOfSize is a JSON BytesValue padded with white space to exactly size bytes.
func jsonBytesOfSize(size int) []byte {
	value := `"` + base64.StdEncoding.EncodeToString(make([]byte, 3*((size-2)/4))) + `"`
	return []byte(value + strings.Repeat(" ", size-len(value)))
}

func assertProbeMessageLimits(t *testing.T, bin string) {
	t.Helper()
	rust := probeHTTP(t, startRustProbe(t, bin).sock)
	goHost := probeHTTP(t, startGoProbe(t))
	for _, tc := range []struct {
		procedure string
		limit     int
	}{{probeEcho, 4 << 20}, {probeEchoLarge, app.MemoryExportImportWireMaxBytes}} {
		for _, size := range []int{tc.limit, tc.limit + 1} {
			assertSameAtSize(t, goHost, rust, tc.procedure, protoType, protoBytesOfSize(size), size > tc.limit)
			assertSameAtSize(t, goHost, rust, tc.procedure, "application/json", jsonBytesOfSize(size), size > tc.limit)
		}
	}
}

// assertSameAtSize posts body to both hosts: the same answer, refused only when over.
func assertSameAtSize(t *testing.T, goHost, rust *http.Client, procedure, codec string, body []byte, over bool) {
	t.Helper()
	header := map[string]string{contentType: codec}
	goStatus, goCode := probePost(t, probeGoHost, goHost, procedure, header, body)
	rsStatus, rsCode := probePost(t, probeRustHost, rust, procedure, header, body)
	if goStatus != rsStatus || goCode != rsCode {
		t.Errorf("%s %s %d bytes: go %d %q, rust %d %q", procedure, codec, len(body), goStatus, goCode, rsStatus, rsCode)
	}
	if over && rsCode != connect.CodeResourceExhausted.String() {
		t.Errorf("%s %d bytes: code %q, want resource_exhausted", procedure, len(body), rsCode)
	}
	if !over && rsStatus != http.StatusOK {
		t.Errorf("%s at the limit: status %d %q", procedure, rsStatus, rsCode)
	}
}

func assertProbeSendCap(t *testing.T, bin string) {
	t.Helper()
	rust := probeHTTP(t, startRustProbe(t, bin).sock)
	goHost := probeHTTP(t, startGoProbe(t))
	assertOversizeFrameRefused(t, probeGoHost, goHost)
	assertOversizeFrameRefused(t, probeRustHost, rust)
}

func assertOversizeFrameRefused(t *testing.T, host string, hc *http.Client) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), contractTimeout)
	defer cancel()
	// No gzip: Go measures the compressed frame, Rust the message, which is stricter.
	streams := connect.NewClient[wrapperspb.UInt32Value, wrapperspb.BytesValue](hc, probeBaseURL+probeStream,
		connect.WithAcceptCompression("gzip", nil, nil))
	stream, err := streams.CallServerStream(ctx, connect.NewRequest(wrapperspb.UInt32(probeOversizeRate)))
	if err != nil {
		t.Fatalf("%s: %v", host, err)
	}
	defer contractCloseQuietly(stream)
	if stream.Receive() {
		t.Errorf("%s delivered a message past the send cap", host)
	}
	if code := connect.CodeOf(stream.Err()); code != connect.CodeResourceExhausted {
		t.Errorf("%s oversize frame: code %v (%v), want resource_exhausted", host, code, stream.Err())
	}
}

func gzipZeros(t *testing.T, size int) []byte {
	t.Helper()
	var buf bytes.Buffer
	w := gzip.NewWriter(&buf)
	if _, err := w.Write(protoBytesOfSize(size)); err != nil {
		t.Fatalf("gzip: %v", err)
	}
	if err := w.Close(); err != nil {
		t.Fatalf("gzip close: %v", err)
	}
	return buf.Bytes()
}

func assertProbeCompression(t *testing.T, bin string) {
	t.Helper()
	rust := probeHTTP(t, startRustProbe(t, bin).sock)
	goHost := probeHTTP(t, startGoProbe(t))
	msg := &wrapperspb.BytesValue{Value: make([]byte, 64<<10)}
	for name, hc := range map[string]*http.Client{probeGoHost: goHost, probeRustHost: rust} {
		// The Go client sends gzip here and accepts it on the response by default.
		res, err := probeUnary[wrapperspb.BytesValue, wrapperspb.BytesValue](t.Context(), hc, probeEcho, msg, connect.WithSendGzip())
		if err != nil || len(res.GetValue()) != len(msg.Value) {
			t.Fatalf("%s gzip round trip: %d bytes, %v", name, len(res.GetValue()), err)
		}
	}
	bomb := gzipZeros(t, 64<<20)
	for _, tc := range []struct {
		name     string
		encoding string
		body     []byte
		want     connect.Code
	}{
		{"zstd", "zstd", []byte{0x28, 0xb5, 0x2f, 0xfd}, connect.CodeUnimplemented},
		{"gzip bomb", "gzip", bomb, connect.CodeResourceExhausted},
	} {
		header := map[string]string{contentType: protoType, "Content-Encoding": tc.encoding}
		goStatus, goCode := probePost(t, probeGoHost, goHost, probeEcho, header, tc.body)
		rsStatus, rsCode := probePost(t, probeRustHost, rust, probeEcho, header, tc.body)
		if goCode != tc.want.String() || rsCode != tc.want.String() || goStatus != rsStatus {
			t.Errorf("%s: go %d %q, rust %d %q, want %s", tc.name, goStatus, goCode, rsStatus, rsCode, tc.want)
		}
	}
}

func assertProbeBounds(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	settings := h2ServerSettings(t, h2Preface(t, probe.sock))
	// SETTINGS_MAX_CONCURRENT_STREAMS and SETTINGS_MAX_HEADER_LIST_SIZE.
	if settings[3] != 250 || settings[6] != 16<<10 {
		t.Errorf("server settings = %v, want 250 streams and 16 KiB headers", settings)
	}
	// The cap is 256 connections: the one above is still open.
	held := make([]net.Conn, 0, 255)
	defer func() {
		for _, c := range held {
			contractCloseQuietly(c)
		}
	}()
	// Each is accepted before the next is dialled: macOS queues 128 and refuses
	// a dial past that, where Linux makes it wait.
	for range 255 {
		conn := h2Preface(t, probe.sock)
		held = append(held, conn)
		h2ServerSettings(t, conn)
	}
	if err := h2Refused(t, probe.sock); err != nil {
		t.Errorf("connection past the cap was not refused: %v", err)
	}
}

// assertProbeUnreadStreams bounds what a peer that reads nothing makes the host
// encode: one message a stream and the few the socket buffer takes. Without the
// paced response body hyper parks a second one for every stream.
func assertProbeUnreadStreams(t *testing.T, bin string) {
	t.Helper()
	const streams, extra = 200, 50
	probe := startRustProbe(t, bin)
	control := probeHTTP(t, probe.sock)
	h2OpenFloods(t, h2Preface(t, probe.sock), streams)
	produced := probeSettled(t, "the unread streams to stop producing", streams, func() int {
		return probeReadStats(t, control).Produced
	})
	t.Logf("produced=%d", produced)
	if produced > streams+extra {
		t.Errorf("%d unread streams took %d messages from their handlers, want at most %d", streams, produced, streams+extra)
	}
}

// assertProbeHeadBound covers HTTP/1.1: an HTTP/2 client may refuse to send past
// the advertised limit, so h2 is covered by the settings check. The request is
// written by hand: the host answers and closes while the head is still being
// sent, and net/http may report that write error instead of the answer.
func assertProbeHeadBound(t *testing.T, bin string) {
	t.Helper()
	conn := probeDial(t, startRustProbe(t, bin).sock)
	head := "POST " + probeEcho + " HTTP/1.1\r\nHost: f\r\nX-Big: " + strings.Repeat("a", 32<<10) + "\r\n\r\n"
	answer := probeAwait(t, func() string {
		// The write fails once the host has closed; the answer is already there.
		_, writeErr := io.WriteString(conn, head)
		line, err := bufio.NewReader(conn).ReadString('\n')
		if err != nil {
			return fmt.Sprintf("read: %v (write: %v)", err, writeErr)
		}
		return line
	})
	if !strings.HasPrefix(answer, "HTTP/1.1 431 ") {
		t.Errorf("32 KiB header: answer %q, want 431", answer)
	}
}

func assertProbeChurn(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	control := probeHTTP(t, probe.sock)
	before, beforeFDs := probeReadStats(t, control), procFDs(t, probe.pid)

	errs := make(chan error, probeChurnClients)
	for worker := range probeChurnClients {
		supervise.Go(t.Context(), "test.rpc-churn-"+strconv.Itoa(worker), func(ctx context.Context) error {
			var err error
			for i := 0; i < probeChurnCycles/probeChurnClients+1 && err == nil; i++ {
				err = probeConnectOnce(ctx, probe.sock)
			}
			errs <- err
			return nil
		})
	}
	for range probeChurnClients {
		if err := <-errs; err != nil {
			t.Fatalf("churn: %v", err)
		}
	}

	testutil.Poll(t, "tasks and descriptors to return to their start", func() bool {
		return probeReadStats(t, control).Tasks <= before.Tasks && procFDs(t, probe.pid) <= beforeFDs
	})
}

func probeConnectOnce(ctx context.Context, sock string) error {
	var protos http.Protocols
	protos.SetUnencryptedHTTP2(true)
	transport := &http.Transport{Protocols: &protos, DialContext: func(dialCtx context.Context, _, _ string) (net.Conn, error) {
		var d net.Dialer
		return d.DialContext(dialCtx, "unix", sock)
	}}
	defer transport.CloseIdleConnections()
	_, err := probeUnary[wrapperspb.BytesValue, wrapperspb.BytesValue](ctx, &http.Client{Transport: transport}, probeEcho,
		&wrapperspb.BytesValue{Value: []byte("x")})
	return err
}

func assertProbeDrain(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	hc := probeHTTP(t, probe.sock)
	ctx, cancel := context.WithTimeout(t.Context(), 2*contractTimeout)
	defer cancel()
	streams := connect.NewClient[wrapperspb.UInt32Value, wrapperspb.BytesValue](hc, probeBaseURL+probeStream)
	paced, err := streams.CallServerStream(ctx, connect.NewRequest(wrapperspb.UInt32(100)))
	if err != nil || !paced.Receive() {
		t.Fatalf("paced stream: %v %v", err, paced.Err())
	}
	// A peer that never reads holds its stream open: the drain deadline must cut it.
	h2OpenFloods(t, h2Preface(t, probe.sock), 4)

	slept := make(chan error, 1)
	supervise.Go(ctx, "test.rpc-drain-unary", func(taskCtx context.Context) error {
		_, serr := probeUnary[wrapperspb.UInt32Value, wrapperspb.UInt32Value](taskCtx, hc, probeSleep, wrapperspb.UInt32(probeDrainedUnaryMillis))
		slept <- serr
		return nil
	})
	testutil.Poll(t, "the unary and the floods to be in the handlers", func() bool {
		view := probeReadStats(t, hc)
		return view.Sleeping == 1 && view.Streams == 5
	})

	if _, err := probeUnary[emptypb.Empty, emptypb.Empty](ctx, hc, probeShutdown, &emptypb.Empty{}); err != nil {
		t.Fatalf("Shutdown: %v", err)
	}
	for paced.Receive() {
	}
	if err := paced.Err(); err != nil {
		t.Errorf("paced stream ended with %v, want a clean end", err)
	}
	contractCloseQuietly(paced)
	if err := <-slept; err != nil {
		t.Errorf("in-flight unary during shutdown: %v", err)
	}
	// serve has returned, so no handler state may be left.
	if line := testutil.Await(t, probe.lines); !strings.Contains(line, `"streams":0`) {
		t.Errorf("after drain: %s, want no live stream", line)
	}
	if err := testutil.Await(t, probe.done); err != nil {
		t.Errorf("probe exit: %v", err)
	}
}
