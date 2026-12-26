//go:build unix

package main

import (
	"bytes"
	"context"
	"errors"
	"io/fs"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"connectrpc.com/connect"
	"golang.org/x/sys/unix"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/pkg/client"
	appstatev1 "github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1/appstatev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
)

// How a host is started, kept, stopped and backed out of (FUG-629). The Go
// host is reached through its own command line, as the desktop reaches it.

// runMainArg turns the test binary into the fugue binary.
const runMainArg = "test-run-main"

// playHostMain runs the Go command line when the arguments ask for it.
func playHostMain(args []string) bool {
	if len(args) < 2 || args[1] != runMainArg {
		return false
	}
	os.Exit(runMain(context.Background(), args[2:], os.Stdout, os.Stderr))
	return true
}

// graceFlag asks a host to stop once no client is left.
const graceFlag = "--app-idle-grace"

// hostCommand is the binary of kind with args, on the scratch directories.
func hostCommand(t *testing.T, kind string, s scratch, args ...string) *exec.Cmd {
	t.Helper()
	var cmd *exec.Cmd
	if kind == probeRustHost {
		cmd = procCommand(t, coreBinary(t, "fugue-hostd"), args...)
	} else {
		exe, err := os.Executable()
		if err != nil {
			t.Fatalf("executable: %v", err)
		}
		cmd = procCommand(t, exe, append([]string{runMainArg}, args...)...)
	}
	cmd.Env = s.env
	return cmd
}

// joinHost says hello on a connection of its own, which holds the lease until
// the client closes its idle connections.
func joinHost(t *testing.T, socket string, kind hostv1.ClientKind) *http.Client {
	t.Helper()
	hc := probeHTTP(t, socket)
	host := hostv1connect.NewHostServiceClient(hc, probeBaseURL)
	if _, err := host.Hello(t.Context(), connect.NewRequest(helloAs(kind, "v1"))); err != nil {
		t.Fatalf("hello: %v", err)
	}
	return hc
}

// stopHost ends a host this test started and requires a clean exit.
func stopHost(t *testing.T, p *proc) {
	t.Helper()
	terminate(t, p)
	if code := exitCodeOf(t, p); code != exitOK {
		t.Fatalf("the host exited %d: %s", code, p.stderr.String())
	}
}

func TestRustHostCommandLine(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			t.Parallel()
			for _, args := range [][]string{
				{},
				{graceFlag},
				{testServe, graceFlag + "=1s"},
				{testServe, graceFlag, "more"},
				{testServe, "--linger"},
			} {
				s := newScratch(t, kind, "")
				var out testutil.SyncBuffer
				cmd := hostCommand(t, kind, s, args...)
				cmd.Stdout = &out
				p := startProc(t, cmd)
				code := exitCodeOf(t, p)
				said := out.String() + p.stderr.String()
				if code != exitUsage || !strings.Contains(said, "usage:") {
					t.Errorf("%q: exit %d, said %q", args, code, said)
				}
				if _, err := os.Stat(filepath.Join(s.dataDir, "host.json")); !errors.Is(err, fs.ErrNotExist) {
					t.Errorf("%q: a host was announced: %v", args, err)
				}
			}
		})
	}
}

// goAppIdleGrace is the grace `serve --app-idle-grace` has.
const goAppIdleGrace = 10 * time.Second

// TestRustHostAppIdle waits out the real grace, so it takes over ten
// seconds: neither command line can shorten it. What a client does to the
// grace is covered with fake clocks in each host's own tests.
func TestRustHostAppIdle(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			t.Parallel()
			s := newScratch(t, kind, "")
			plain := startProc(t, hostCommand(t, kind, s, testServe))
			awaitServing(t, plain, s.dataDir)
			assertOwnSession(t, plain, false)
			stopHost(t, plain)

			p := startProc(t, hostCommand(t, kind, s, testServe, graceFlag))
			socket := awaitServing(t, p, s.dataDir).SocketPath
			assertOwnSession(t, p, true)
			app := joinHost(t, socket, hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND)
			clk := testutil.OSClock()
			left := clk.Now()
			app.CloseIdleConnections()
			if code := exitCodeOf(t, p); code != exitOK {
				t.Fatalf("exit %d after the last client left: %s", code, p.stderr.String())
			}
			if waited := clk.Now().Sub(left); waited < goAppIdleGrace {
				t.Errorf("the host left %v after its last client, want at least %v", waited, goAppIdleGrace)
			}
			if _, err := os.Stat(filepath.Join(s.dataDir, "host.json")); !errors.Is(err, fs.ErrNotExist) {
				t.Errorf("host.json is left behind: %v", err)
			}
		})
	}
}

// assertOwnSession checks whether the host leads a session of its own, which
// is what keeps it alive when the group of the app that started it is signalled.
func assertOwnSession(t *testing.T, p *proc, want bool) {
	t.Helper()
	sid, err := unix.Getsid(p.cmd.Process.Pid)
	if err != nil {
		t.Fatalf("session of the host: %v", err)
	}
	if got := sid == p.cmd.Process.Pid; got != want {
		t.Errorf("the host leads its own session: %v, want %v", got, want)
	}
}

// TestRustHostsRefuseEachOther starts one host on the data directory of the other,
// in both orders: the second leaves, says why and touches nothing.
func TestRustHostsRefuseEachOther(t *testing.T) {
	t.Parallel()
	for _, order := range []struct {
		first, second, why string
		code               int
	}{
		{probeGoHost, probeRustHost, "is already locked", client.ExitDataDirInUse},
		// The Go host takes the socket before the lock, so that is what it
		// finds taken.
		{probeRustHost, probeGoHost, "answers a probe", exitFailure},
	} {
		t.Run(order.first+" then "+order.second, func(t *testing.T) {
			t.Parallel()
			s := newScratch(t, order.first, "")
			first := startProc(t, hostCommand(t, order.first, s, testServe))
			socket := awaitServing(t, first, s.dataDir).SocketPath
			announced := readScratchFile(t, s.dataDir, "host.json")

			second := startProc(t, hostCommand(t, order.second, s, testServe))
			if code := exitCodeOf(t, second); code != order.code || !strings.Contains(second.stderr.String(), order.why) {
				t.Errorf("the second host exited %d, want %d saying %q: %s", code, order.code, order.why, second.stderr.String())
			}
			if !bytes.Equal(announced, readScratchFile(t, s.dataDir, "host.json")) {
				t.Error("the second host changed host.json")
			}
			joinHost(t, socket, hostv1.ClientKind_CLIENT_KIND_CLI)
			stopHost(t, first)
		})
	}
}

func readScratchFile(t *testing.T, dir, name string) []byte {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(filepath.Join(dir, name)))
	if err != nil {
		t.Fatalf("read %s: %v", name, err)
	}
	return raw
}

// TestRustHostSocketGivenUp: a Go host started at the same moment holds the
// socket until it finds the data directory locked; fugue-hostd then serves.
func TestRustHostSocketGivenUp(t *testing.T) {
	t.Parallel()
	s := newScratch(t, probeGoHost, "")
	p := spawnHost(t, probeGoHost, s)
	socket := awaitServing(t, p, s.dataDir).SocketPath
	stopHost(t, p)
	taken, err := new(net.ListenConfig).Listen(t.Context(), "unix", socket)
	if err != nil {
		t.Fatalf("take the socket: %v", err)
	}
	p = spawnHost(t, probeRustHost, s)
	probed := make(chan error, 1)
	supervise.Go(t.Context(), "test.give-socket-up", func(context.Context) error {
		conn, err := taken.Accept() // fugue-hostd asks whether the socket is served
		if err == nil {
			err = conn.Close()
		}
		probed <- errors.Join(err, taken.Close())
		return nil
	})
	if err := testutil.Await(t, probed); err != nil {
		t.Fatalf("give the socket up: %v", err)
	}
	awaitServing(t, p, s.dataDir)
	stopHost(t, p)
}

// savedWindows starts the host of kind, saves the window put, if any, and
// returns the ids of the saved windows; while runs while the host serves.
func savedWindows(t *testing.T, kind string, s scratch, put string, while func(*proc)) []string {
	t.Helper()
	p := spawnHost(t, kind, s)
	hc := joinHost(t, awaitServing(t, p, s.dataDir).SocketPath, hostv1.ClientKind_CLIENT_KIND_APP)
	app := appstatev1connect.NewAppStateServiceClient(hc, probeBaseURL)
	if put != "" {
		req := &appstatev1.PutWindowRequest{CommandId: "put " + put, WindowId: put, Layout: []byte(`{"schema_version":1}`)}
		if _, err := app.PutWindow(t.Context(), connect.NewRequest(req)); err != nil {
			t.Fatalf("save a window on the %s host: %v", kind, err)
		}
	}
	res, err := app.ListWindows(t.Context(), connect.NewRequest(&appstatev1.ListWindowsRequest{}))
	if err != nil {
		t.Fatalf("list the windows of the %s host: %v", kind, err)
	}
	ids := make([]string, 0, len(res.Msg.GetWindows()))
	for _, window := range res.Msg.GetWindows() {
		ids = append(ids, window.GetWindowId())
	}
	slices.Sort(ids)
	if while != nil {
		while(p)
	}
	stopHost(t, p)
	return ids
}

// restoreBackup runs `fugue-hostd restore-backup` and returns its exit code
// and what it wrote.
func restoreBackup(t *testing.T, s scratch, name ...string) (int, string) {
	t.Helper()
	var out testutil.SyncBuffer
	cmd := hostCommand(t, probeRustHost, s, append([]string{"restore-backup"}, name...)...)
	cmd.Stdout = &out
	p := startProc(t, cmd)
	code := exitCodeOf(t, p)
	return code, strings.TrimSpace(out.String())
}

// TestRustHostWayBack goes from data of the Go host to fugue-hostd and back:
// the Go host opens what fugue-hostd wrote as it is, and the copy taken before
// that once it is restored.
func TestRustHostWayBack(t *testing.T) {
	t.Parallel()
	s := newScratch(t, probeGoHost, "")
	savedWindows(t, probeGoHost, s, windowOne, nil)

	savedWindows(t, probeRustHost, s, windowTwo, func(p *proc) {
		said := p.stderr.String()
		for _, line := range []string{"copying the database before the first start, ", "the database is copied"} {
			if !strings.Contains(said, line) {
				t.Errorf("fugue-hostd did not say %q: %s", line, said)
			}
		}
		_, listed := restoreBackup(t, s)
		name, _, _ := strings.Cut(listed, " ")
		if code, _ := restoreBackup(t, s, name); code != client.ExitDataDirInUse {
			t.Errorf("a restore under a running host exited %d, want %d", code, client.ExitDataDirInUse)
		}
	})

	both := []string{windowOne, windowTwo}
	if got := savedWindows(t, probeGoHost, s, "", nil); !slices.Equal(got, both) {
		t.Errorf("the Go host reads %q from what fugue-hostd wrote, want %q", got, both)
	}

	code, listed := restoreBackup(t, s)
	if code != exitOK || !strings.HasPrefix(listed, "pre-rust-000001-") || strings.Contains(listed, "\n") {
		t.Fatalf("the list of backups: exit %d, %q", code, listed)
	}
	name, _, _ := strings.Cut(listed, " ")
	replaced := restored(t, s, name)
	if got, want := savedWindows(t, probeGoHost, s, "", nil), []string{windowOne}; !slices.Equal(got, want) {
		t.Errorf("the Go host reads %q from the restored copy, want %q", got, want)
	}
	restored(t, s, replaced)
	if got := savedWindows(t, probeGoHost, s, "", nil); !slices.Equal(got, both) {
		t.Errorf("the Go host reads %q from what the restore had replaced, want %q", got, both)
	}
}

// restored puts the backup `name` back and returns the name it says the
// replaced database has.
func restored(t *testing.T, s scratch, name string) string {
	t.Helper()
	code, said := restoreBackup(t, s, name)
	_, kept, found := strings.Cut(said, "put it back with: fugue-hostd restore-backup ")
	if code != exitOK || !found || !strings.HasPrefix(kept, "replaced-") {
		t.Fatalf("restore %s: exit %d, %q", name, code, said)
	}
	return kept
}
