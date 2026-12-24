package main

import (
	"bufio"
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/emptypb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// Harness of the transport checks of the Rust RPC stack (FUG-570): the rpc_probe
// example of fugue-rpc, and a Go connect server with the same procedures to
// compare against.

const (
	probeService   = "/fugue.probe.v1.Probe/"
	probeEcho      = probeService + "Echo"
	probeEchoLarge = probeService + "EchoLarge"
	probeSleep     = probeService + "Sleep"
	probeFail      = probeService + "Fail"
	probeStats     = probeService + "Stats"
	probeShutdown  = probeService + "Shutdown"
	probeStream    = probeService + "Stream"
	probeBaseURL   = "http://fugue"
	probeRustHost  = "rust"
	probeGoHost    = "go"
	contentType    = "Content-Type"
	protoType      = "application/proto"
	// The Go host's Subscribe frame cap, and the Stream rate that asks for one message past it.
	probeSendMaxBytes = 4 << 20
	probeOversizeRate = math.MaxUint32
	// A counter that reads the same this many polls in a row has stopped moving.
	probeSettlePolls = 30
)

var errProbeServed = errors.New("the server answered")

type probeStatsView struct {
	Tasks    int `json:"tasks"`
	Streams  int `json:"streams"`
	Produced int `json:"produced"`
	Sleeping int `json:"sleeping"`
}

type rustProbe struct {
	sock  string
	pid   int
	lines chan string
	done  chan error
}

// buildReleaseRPCProbe is the probe the soak measures; the transport test
// builds its own, so the core job's check sees that it drives a core binary.
func buildReleaseRPCProbe(t *testing.T) string {
	t.Helper()
	return testutil.BuildCoreExample(t, filepath.Join("..", "..", "core"), "fugue-rpc", "rpc_probe", true)
}

func startRustProbe(t *testing.T, bin string) *rustProbe {
	t.Helper()
	sock := filepath.Join(shortTempDir(t, "fg-pr"), "s")
	cmd := exec.CommandContext(t.Context(), bin)
	cmd.Env = append(os.Environ(), "FUGUE_PROBE_SOCKET="+sock)
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatalf("stdout pipe: %v", err)
	}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		t.Fatalf("start rpc_probe: %v", err)
	}
	p := &rustProbe{sock: sock, pid: cmd.Process.Pid, lines: make(chan string, 4), done: make(chan error, 1)}
	supervise.Go(t.Context(), "test.rpc-probe-wait", func(context.Context) error {
		scanner := bufio.NewScanner(out)
		for scanner.Scan() {
			p.lines <- scanner.Text()
		}
		// Wait closes the pipe, so the scan must finish first.
		p.done <- errors.Join(scanner.Err(), cmd.Wait())
		return nil
	})
	ready := make(chan error, 1)
	supervise.Go(t.Context(), "test.rpc-probe-ready", func(context.Context) error {
		select {
		case <-p.lines:
			ready <- nil
		case err := <-p.done:
			ready <- fmt.Errorf("rpc_probe exited before ready: %w", err)
		}
		return nil
	})
	if err := testutil.Await(t, ready); err != nil {
		t.Fatal(err)
	}
	return p
}

// probeAwait runs f, which blocks on the peer, under the hang guard of the test.
func probeAwait[T any](t *testing.T, f func() T) T {
	t.Helper()
	out := make(chan T, 1)
	supervise.Go(t.Context(), "test.rpc-probe-await", func(context.Context) error {
		out <- f()
		return nil
	})
	return testutil.Await(t, out)
}

// probeSettled waits until read stops changing at a value of at least floor.
func probeSettled(t *testing.T, what string, floor int, read func() int) int {
	t.Helper()
	last, same := -1, 0
	testutil.Poll(t, what, func() bool {
		v := read()
		if v == last && v >= floor {
			same++
		} else {
			same = 0
		}
		last = v
		return same >= probeSettlePolls
	})
	return last
}

// startGoProbe serves the same procedures with connect-go, limited like the Go host.
func startGoProbe(t *testing.T) string {
	t.Helper()
	sock := filepath.Join(shortTempDir(t, "fg-gp"), "s")
	var lc net.ListenConfig
	ln, err := lc.Listen(t.Context(), "unix", sock)
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	echo := func(_ context.Context, r *connect.Request[wrapperspb.BytesValue]) (*connect.Response[wrapperspb.BytesValue], error) {
		return connect.NewResponse(r.Msg), nil
	}
	mux := http.NewServeMux()
	// 4 MiB is the Rust default for a method with no limit of its own.
	mux.Handle(probeEcho, connect.NewUnaryHandler(probeEcho, echo, connect.WithReadMaxBytes(4<<20)))
	mux.Handle(probeEchoLarge, connect.NewUnaryHandler(probeEchoLarge, echo, connect.WithReadMaxBytes(app.MemoryExportImportWireMaxBytes)))
	mux.Handle(probeStream, connect.NewServerStreamHandler(probeStream, goProbeFlood, connect.WithSendMaxBytes(probeSendMaxBytes)))
	var protos http.Protocols
	protos.SetHTTP1(true)
	protos.SetUnencryptedHTTP2(true)
	srv := &http.Server{Handler: mux, Protocols: &protos, ReadHeaderTimeout: contractTimeout}
	served := supervise.Go(t.Context(), "test.go-probe-serve", func(context.Context) error {
		if err := srv.Serve(ln); !errors.Is(err, http.ErrServerClosed) {
			return fmt.Errorf("serve the go probe: %w", err)
		}
		return nil
	})
	t.Cleanup(func() {
		if err := srv.Close(); err != nil {
			t.Logf("close go probe: %v", err)
		}
		if err := served.Wait(); err != nil {
			t.Logf("go probe serve: %v", err)
		}
	})
	return sock
}

func goProbeFlood(ctx context.Context, r *connect.Request[wrapperspb.UInt32Value], s *connect.ServerStream[wrapperspb.BytesValue]) error {
	size := 64 << 10
	if r.Msg.GetValue() == probeOversizeRate {
		size = probeSendMaxBytes
	}
	msg := &wrapperspb.BytesValue{Value: make([]byte, size)}
	for ctx.Err() == nil {
		if err := s.Send(msg); err != nil {
			return fmt.Errorf("send a flood message: %w", err)
		}
	}
	return nil
}

// probeHTTP is one client connection pool: h2c like the Go client, or http/1.1.
func probeHTTP(t *testing.T, sock string, h2 bool) *http.Client {
	t.Helper()
	var protos http.Protocols
	if h2 {
		protos.SetUnencryptedHTTP2(true)
	} else {
		protos.SetHTTP1(true)
	}
	transport := &http.Transport{
		Protocols:          &protos,
		DisableCompression: true,
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			var d net.Dialer
			return d.DialContext(ctx, "unix", sock)
		},
	}
	t.Cleanup(transport.CloseIdleConnections)
	return &http.Client{Transport: transport}
}

func probeUnary[Req, Res any](ctx context.Context, hc *http.Client, procedure string, msg *Req, opts ...connect.ClientOption) (*Res, error) {
	res, err := connect.NewClient[Req, Res](hc, probeBaseURL+procedure, opts...).CallUnary(ctx, connect.NewRequest(msg))
	if err != nil {
		return nil, fmt.Errorf("call %s: %w", procedure, err)
	}
	return res.Msg, nil
}

func probeReadStats(t *testing.T, hc *http.Client) probeStatsView {
	t.Helper()
	res, err := probeUnary[emptypb.Empty, wrapperspb.StringValue](t.Context(), hc, probeStats, &emptypb.Empty{})
	if err != nil {
		t.Fatalf("Stats: %v", err)
	}
	var view probeStatsView
	if err := json.Unmarshal([]byte(res.Value), &view); err != nil {
		t.Fatalf("decode stats %q: %v", res.Value, err)
	}
	return view
}

// probePost sends a raw body and returns the HTTP status and the Connect error code.
func probePost(t *testing.T, host string, hc *http.Client, procedure string, header map[string]string, body []byte) (int, string) {
	t.Helper()
	// A hang guard, not a speed budget: a 32 MiB body through -race on a loaded
	// runner takes several seconds.
	ctx, cancel := context.WithTimeout(t.Context(), testutil.HangTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, probeBaseURL+procedure, strings.NewReader(string(body)))
	if err != nil {
		t.Fatalf("request: %v", err)
	}
	for k, v := range header {
		req.Header.Set(k, v)
	}
	res, err := hc.Do(req)
	if err != nil {
		t.Fatalf("%s host: POST %s: %v", host, procedure, err)
	}
	defer contractCloseQuietly(res.Body)
	data, err := io.ReadAll(res.Body)
	if err != nil {
		t.Fatalf("%s host: read response: %v", host, err)
	}
	var wire struct {
		Code string `json:"code"`
	}
	if res.StatusCode != http.StatusOK && len(data) > 0 && data[0] == '{' {
		if err := json.Unmarshal(data, &wire); err != nil {
			t.Fatalf("decode error body: %v", err)
		}
	}
	return res.StatusCode, wire.Code
}

// probeDial opens a raw connection to sock, closed with the test.
func probeDial(t *testing.T, sock string) net.Conn {
	t.Helper()
	var d net.Dialer
	conn, err := d.DialContext(t.Context(), "unix", sock)
	if err != nil {
		t.Fatalf("dial: %v", err)
	}
	t.Cleanup(func() { contractCloseQuietly(conn) })
	return conn
}

// h2PrefaceBytes is a client preface with the largest flow windows, so only the
// server's own buffering limits what it holds.
func h2PrefaceBytes() []byte {
	const maxWindow = 1<<31 - 1
	setting := binary.BigEndian.AppendUint32([]byte{0, 4}, maxWindow)
	out := []byte("PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
	out = append(out, h2Frame(4, 0, 0, setting)...)
	return append(out, h2Frame(8, 0, 0, binary.BigEndian.AppendUint32(nil, maxWindow-65535))...)
}

// h2Preface opens a hand-written HTTP/2 connection.
func h2Preface(t *testing.T, sock string) net.Conn {
	t.Helper()
	conn := probeDial(t, sock)
	if _, err := conn.Write(h2PrefaceBytes()); err != nil {
		t.Fatalf("preface: %v", err)
	}
	return conn
}

// h2Refused sends a preface on a new connection and reports nil when the server
// closed it without a byte. The close may reach the client at the write or at
// the read; silence is not a refusal and fails the hang guard.
func h2Refused(t *testing.T, sock string) error {
	t.Helper()
	conn := probeDial(t, sock)
	err := probeAwait(t, func() error {
		if _, err := conn.Write(h2PrefaceBytes()); err != nil {
			return fmt.Errorf("write the preface: %w", err)
		}
		n, err := conn.Read(make([]byte, 9))
		if n != 0 {
			return fmt.Errorf("%w: %d bytes", errProbeServed, n)
		}
		return fmt.Errorf("read the settings: %w", err)
	})
	if errors.Is(err, io.EOF) || errors.Is(err, syscall.EPIPE) || errors.Is(err, syscall.ECONNRESET) {
		return nil
	}
	return err
}

func h2Frame(kind, flags byte, stream uint32, payload []byte) []byte {
	n := len(payload)
	out := []byte{byte(n >> 16 & 0xff), byte(n >> 8 & 0xff), byte(n & 0xff), kind, flags}
	out = binary.BigEndian.AppendUint32(out, stream)
	return append(out, payload...)
}

// h2ServerSettings reads the server's first frame, which is its SETTINGS.
func h2ServerSettings(t *testing.T, conn net.Conn) map[uint16]uint32 {
	t.Helper()
	type frame struct {
		kind    byte
		payload []byte
		err     error
	}
	got := probeAwait(t, func() frame {
		head := make([]byte, 9)
		if _, err := io.ReadFull(conn, head); err != nil {
			return frame{err: err}
		}
		payload := make([]byte, int(head[0])<<16|int(head[1])<<8|int(head[2]))
		_, err := io.ReadFull(conn, payload)
		return frame{kind: head[3], payload: payload, err: err}
	})
	if got.err != nil || got.kind != 4 {
		t.Fatalf("first server frame: type %d (%v), want SETTINGS", got.kind, got.err)
	}
	out := map[uint16]uint32{}
	for payload := got.payload; len(payload) >= 6; payload = payload[6:] {
		out[binary.BigEndian.Uint16(payload)] = binary.BigEndian.Uint32(payload[2:])
	}
	return out
}

// h2OpenFloods opens n flood streams on conn and never reads the answers.
func h2OpenFloods(t *testing.T, conn net.Conn, n uint32) {
	t.Helper()
	literal := func(out, prefix []byte, value string) []byte {
		out = append(out, prefix...)
		out = append(out, byte(len(value)&0x7f))
		return append(out, value...)
	}
	// :method POST and :scheme http are static table entries.
	block := []byte{0x83, 0x86}
	block = literal(block, []byte{0x04}, probeStream)
	block = literal(block, []byte{0x01}, "fugue")
	block = literal(block, []byte{0x0f, 0x10}, "application/connect+proto")
	out := make([]byte, 0, int(n)*(len(block)+23))
	for i := range n {
		id := 2*i + 1
		out = append(out, h2Frame(1, 0x4, id, block)...)
		out = append(out, h2Frame(0, 0x1, id, []byte{0, 0, 0, 0, 0})...)
	}
	if _, err := conn.Write(out); err != nil {
		t.Fatalf("open flood streams: %v", err)
	}
}

// procFDs counts the open descriptors of pid. Only Linux has /proc; elsewhere it
// reports zero and the churn check rests on the task count.
func procFDs(t *testing.T, pid int) int {
	t.Helper()
	if runtime.GOOS != "linux" {
		return 0
	}
	entries, err := os.ReadDir("/proc/" + strconv.Itoa(pid) + "/fd")
	if err != nil {
		t.Fatalf("count descriptors: %v", err)
	}
	return len(entries)
}
