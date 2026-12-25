//go:build coresoak && linux

// The long transport checks of the Rust RPC stack (FUG-570). The 10 minute run
// is not part of any CI job; CI only vets this file. Re-run it in the ticket
// that upgrades connectrpc, buffa or hyper:
//
//	go run ./cmd/fuguegate exclusive -- go test -tags coresoak -run TestRustRPCSoak -timeout 40m -v ./cmd/fugue
//
// It counts messages and bytes and reads no clock: speed budgets are in
// internal/perf.
package main

import (
	"bufio"
	"context"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

const (
	soakStreams = 200
	soakRate    = 100
	// Ten minutes of soakStreams at soakRate.
	soakMessages = 12_000_000
	// About half a minute of them, well inside the hang guard of testutil.Poll.
	soakSample = 600_000
	soakEchoes = 500
	// Growth of the resident set allowed over the first sample under load.
	soakRSSSlackKiB = 16 << 10
)

func rssKiB(t *testing.T, pid int) int {
	t.Helper()
	f, err := os.Open("/proc/" + strconv.Itoa(pid) + "/status")
	if err != nil {
		t.Fatalf("proc status: %v", err)
	}
	defer contractCloseQuietly(f)
	s := bufio.NewScanner(f)
	for s.Scan() {
		if rest, ok := strings.CutPrefix(s.Text(), "VmRSS:"); ok {
			n, err := strconv.Atoi(strings.Fields(rest)[0])
			if err != nil {
				t.Fatalf("parse VmRSS: %v", err)
			}
			return n
		}
	}
	t.Fatalf("no VmRSS: %v", s.Err())
	return 0
}

// buildReleaseProbe builds rpc_probe with optimisations, capped at four jobs.
func buildReleaseProbe(t *testing.T) string {
	t.Helper()
	core, err := filepath.Abs(filepath.Join("..", "..", "core"))
	if err != nil {
		t.Fatalf("core directory: %v", err)
	}
	target := filepath.Join(core, "target")
	cmd := procCommand(t, "cargo", "build", "--locked", "-p", "fugue-rpc", "--example", "rpc_probe",
		"--target-dir", target, "--release", "-j", "4")
	cmd.Dir = core
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("cargo build rpc_probe: %v\n%s", err, out)
	}
	return filepath.Join(target, "release", "examples", "rpc_probe")
}

// TestRustRPCSoak runs the three checks one after the other, so none shares the
// CPU with another.
func TestRustRPCSoak(t *testing.T) {
	t.Parallel()
	bin := buildReleaseProbe(t)
	soakSlowHandshake(t, bin)
	soakNeverReads(t, bin)
	soakStreaming(t, bin)
}

// soakReaders counts what the streams of the long run deliver and how many ended.
type soakReaders struct{ received, ended atomic.Int64 }

// soakOpenStreams opens the streams of the long run, all on one client, and
// reads them until ctx is cancelled.
func soakOpenStreams(ctx context.Context, t *testing.T, sock string) *soakReaders {
	t.Helper()
	shared := probeHTTP(t, sock)
	client := connect.NewClient[wrapperspb.UInt32Value, wrapperspb.BytesValue](shared, probeBaseURL+probeStream)
	readers := &soakReaders{}
	for i := range soakStreams {
		stream, err := client.CallServerStream(ctx, connect.NewRequest(wrapperspb.UInt32(soakRate)))
		if err != nil {
			t.Fatalf("stream %d: %v", i, err)
		}
		supervise.Go(ctx, "test.soak-reader-"+strconv.Itoa(i), func(context.Context) error {
			for stream.Receive() {
				readers.received.Add(1)
			}
			// Only the cancel at the end of the run may end a stream.
			if err := stream.Err(); ctx.Err() == nil {
				t.Errorf("stream ended during the run: %v", err)
			}
			readers.ended.Add(1)
			contractCloseQuietly(stream)
			return nil
		})
	}
	return readers
}

// soakAnswers checks that unary calls are still served beside the streams.
func soakAnswers(ctx context.Context, t *testing.T, hc *http.Client) {
	t.Helper()
	for range soakEchoes {
		msg := &wrapperspb.BytesValue{Value: []byte("x")}
		if _, err := probeUnary[wrapperspb.BytesValue, wrapperspb.BytesValue](ctx, hc, probeEcho, msg); err != nil {
			t.Fatalf("Echo: %v", err)
		}
	}
}

func soakStreaming(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	control := probeHTTP(t, probe.sock)
	readers := soakOpenStreams(ctx, t, probe.sock)

	var firstRSS, firstTasks int
	for target := int64(soakSample); target <= soakMessages; target += soakSample {
		testutil.Poll(t, "the next sample of messages", func() bool { return readers.received.Load() >= target })
		soakAnswers(ctx, t, control)
		view, rss := probeReadStats(t, control), rssKiB(t, probe.pid)
		if firstRSS == 0 {
			firstRSS, firstTasks = rss, view.Tasks
		}
		t.Logf("messages=%d rss=%dKiB tasks=%d streams=%d", target, rss, view.Tasks, view.Streams)
		if view.Streams != soakStreams || readers.ended.Load() != 0 {
			t.Fatalf("streams=%d ended=%d, want %d and none", view.Streams, readers.ended.Load(), soakStreams)
		}
		if rss > firstRSS+soakRSSSlackKiB || view.Tasks > firstTasks+soakStreams/10 {
			t.Fatalf("growth: rss %d -> %d KiB, tasks %d -> %d", firstRSS, rss, firstTasks, view.Tasks)
		}
	}
	cancel()
	testutil.Poll(t, "the streams to end after the cancel", func() bool {
		return readers.ended.Load() == soakStreams && probeReadStats(t, control).Streams == 0
	})
}

// soakNeverReads measures what a peer that opens streams and reads nothing costs
// each host, and bounds it for the Rust one.
func soakNeverReads(t *testing.T, bin string) {
	t.Helper()
	for _, conns := range []int{1, 4} {
		for _, streams := range []uint32{1, soakStreams} {
			probe := startRustProbe(t, bin)
			control := probeHTTP(t, probe.sock)
			before := rssKiB(t, probe.pid)
			open := conns * int(streams)
			soakNeverRead(t, probe.sock, conns, streams)
			probeSettled(t, "the unread streams to stop producing", open, func() int { return probeReadStats(t, control).Produced })
			grew := rssKiB(t, probe.pid) - before
			t.Logf("rust conns=%d streams=%d: grew %d KiB", conns, streams, grew)
			// One 64 KiB message a stream, the allocator's rounding and 8 MiB of slack.
			if grew > open*100+8<<10 {
				t.Errorf("%d unread streams grew the host by %d KiB", open, grew)
			}

			sock := startGoProbe(t)
			before = rssKiB(t, os.Getpid())
			soakNeverRead(t, sock, conns, streams)
			after := probeSettled(t, "the Go host's memory to settle", 0, func() int { return rssKiB(t, os.Getpid()) >> 10 })
			t.Logf("go conns=%d streams=%d: grew %d KiB", conns, streams, after<<10-before)
		}
	}
}

func soakNeverRead(t *testing.T, sock string, conns int, streams uint32) {
	t.Helper()
	for range conns {
		h2OpenFloods(t, h2Preface(t, sock), streams)
	}
}

// soakSlowHandshake checks that a peer that never completes a request is closed;
// the hang guard of testutil.Await is twice the 30 s timeout.
func soakSlowHandshake(t *testing.T, bin string) {
	t.Helper()
	probe := startRustProbe(t, bin)
	for name, sent := range map[string]string{"silent": "", "half preface": "PRI * HTTP/2.0\r\n"} {
		conn := probeDial(t, probe.sock)
		if _, err := io.WriteString(conn, sent); err != nil {
			t.Fatalf("write: %v", err)
		}
		if n := probeAwait(t, func() int {
			reply, err := io.ReadAll(conn)
			if err != nil {
				t.Errorf("%s: %v", name, err)
			}
			return len(reply)
		}); n != 0 {
			t.Errorf("%s: %d bytes back before the close", name, n)
		}
	}
}
