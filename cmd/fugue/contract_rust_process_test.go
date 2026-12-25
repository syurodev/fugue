package main

import (
	"bufio"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// The host as a process: stop signals, the data directory lock and what it
// refuses to start on.

func processCases() []contractCase {
	// The Go host removes host.json before it drains, fugue-hostd after.
	cut := func() []contractGap {
		return hostdLogs(stepExitFiles, contractGap{step: stepExitFiles, field: "host.json", goWant: absent, rustWant: privateFile})
	}
	return []contractCase{
		{name: "one terminate signal", run: runSignal(syscall.SIGTERM), gaps: hostdLogs(stepExitFiles)},
		{name: "one interrupt", run: runSignal(syscall.SIGINT), gaps: hostdLogs(stepExitFiles)},
		{name: "a second terminate signal ends the drain", run: runSecondSignal(syscall.SIGTERM), gaps: cut()},
		{name: "a second interrupt ends the drain", run: runSecondSignal(syscall.SIGINT), gaps: cut()},
		{name: "a second host on a held data directory", run: runSecondHost, gaps: hostdLogs("files after the second host")},
	}
}

func runSignal(sig syscall.Signal) func(*contractHost) {
	return func(h *contractHost) {
		h.signal(sig)
		h.exit()
	}
}

// runSecondSignal signals a host twice while a request holds its drain open.
func runSecondSignal(sig syscall.Signal) func(*contractHost) {
	return func(h *contractHost) {
		holdHello(h.t, h.socket)
		h.signal(sig)
		testutil.Poll(h.t, "the host to stop listening", func() bool {
			_, err := os.Stat(h.socket)
			return errors.Is(err, os.ErrNotExist)
		})
		h.signal(sig)
		h.exit()
	}
}

// holdHello sends the head of a Hello whose body never comes. The host answers
// 100 Continue once its handler waits for it.
func holdHello(t *testing.T, sockPath string) {
	t.Helper()
	conn := probeDial(t, sockPath)
	head := "POST /fugue.host.v1.HostService/Hello HTTP/1.1\r\nHost: f\r\nContent-Type: application/proto\r\n" +
		"Expect: 100-continue\r\nContent-Length: 10\r\n\r\n"
	if _, err := io.WriteString(conn, head); err != nil {
		t.Fatalf("write the request head: %v", err)
	}
	reply := probeAwait(t, func() string {
		line, err := bufio.NewReader(conn).ReadString('\n')
		if err != nil {
			return err.Error()
		}
		return line
	})
	if !strings.Contains(reply, "100 Continue") {
		t.Fatalf("answer to the request head: %q", reply)
	}
}

func runSecondHost(h *contractHost) {
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	second := spawnHost(h.t, h.kind, h.scratch)
	h.record("second host", map[string]any{fieldCode: exitCodeOf(h.t, second)})
	// The loser must have left the discovery files of the winner in place.
	h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	h.record("files after the second host", h.files())
	contractCall(h, "the first still answers", conn.host.HostStatus, &hostv1.HostStatusRequest{})
}

func contractExitCode(t *testing.T, err error) int {
	t.Helper()
	var exit *exec.ExitError
	switch {
	case err == nil:
		return exitOK
	case errors.As(err, &exit):
		return exit.ExitCode()
	default:
		t.Fatalf("wait for the process: %v", err)
		return 0
	}
}

// TestRustHostdStartupRefusals covers what keeps a host from serving at all.
func TestRustHostdStartupRefusals(t *testing.T) {
	t.Parallel()
	t.Run("broad data directory", func(t *testing.T) {
		t.Parallel()
		assertBroadDataDir(t)
	})
	t.Run("data directory by default", func(t *testing.T) {
		t.Parallel()
		assertDefaultDataDir(t)
	})
	t.Run("symlinked data directory", func(t *testing.T) {
		t.Parallel()
		assertSymlinkedDataDir(t)
	})
	t.Run("held lock", func(t *testing.T) {
		t.Parallel()
		assertHeldLock(t)
	})
	t.Run("newer schema", func(t *testing.T) {
		t.Parallel()
		assertNewerSchema(t)
	})
	t.Run("closed stderr", func(t *testing.T) {
		t.Parallel()
		assertRustExitsWithClosedStderr(t)
	})
}

// assertBroadDataDir pins ADR 0008: the Go host tightens a data directory open
// to others and serves, fugue-hostd refuses it.
func assertBroadDataDir(t *testing.T) {
	t.Helper()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			s := newScratch(t, kind, "")
			if err := syscall.Chmod(s.dataDir, 0o755); err != nil {
				t.Fatalf("chmod: %v", err)
			}
			host := spawnHost(t, kind, s)
			want := os.FileMode(0o755)
			if kind == probeGoHost {
				want = 0o700
				awaitServing(t, host, s.dataDir)
			} else if code := exitCodeOf(t, host); code != exitFailure {
				t.Errorf("exit code %d on a 0755 data directory, want %d", code, exitFailure)
			}
			info, err := os.Stat(s.dataDir)
			if err != nil || info.Mode().Perm() != want {
				t.Errorf("the data directory is %v (%v), want %o", info.Mode(), err, want)
			}
		})
	}
}

// assertHeldLock starts each host on a data directory whose lock is held with
// no socket to find: the Go host exits with its in-use code, fugue-hostd with
// the general failure.
func assertHeldLock(t *testing.T) {
	t.Helper()
	for kind, want := range map[string]int{probeGoHost: client.ExitDataDirInUse, probeRustHost: exitFailure} {
		t.Run(kind, func(t *testing.T) {
			s := newScratch(t, kind, "")
			lock, err := storage.AcquireLock(s.dataDir)
			if err != nil {
				t.Fatalf("hold the data directory: %v", err)
			}
			t.Cleanup(func() {
				if err := lock.Release(); err != nil {
					t.Errorf("release the data directory: %v", err)
				}
			})
			if code := exitCodeOf(t, spawnHost(t, kind, s)); code != want {
				t.Errorf("exit code %d on a held data directory, want %d", code, want)
			}
		})
	}
}

// assertNewerSchema pins that the Go host refuses a database from a newer
// Fugue and that fugue-hostd, which does not open it, serves.
func assertNewerSchema(t *testing.T) {
	t.Helper()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			s := newScratch(t, kind, "")
			seedNewerSchema(t, t.Context(), s.dataDir)
			host := spawnHost(t, kind, s)
			if kind == probeRustHost {
				awaitServing(t, host, s.dataDir)
			} else if code := exitCodeOf(t, host); code != client.ExitStoreUnsupported {
				t.Errorf("exit code %d on a newer schema, want %d", code, client.ExitStoreUnsupported)
			}
		})
	}
}

// assertDefaultDataDir starts each host with no data directory named: both
// create <user config dir>/Fugue, private. On macOS the Go host takes the
// directory under HOME and fugue-hostd still honours XDG_CONFIG_HOME.
func assertDefaultDataDir(t *testing.T) {
	t.Helper()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			s := newScratch(t, kind, "")
			configHome, home := shortTempDir(t, "fg-x"+kind), shortTempDir(t, "fg-h"+kind)
			s.setEnv("HOME", home)
			s.setEnv("XDG_CONFIG_HOME", configHome)
			s.env = slices.DeleteFunc(s.env, func(entry string) bool {
				return strings.HasPrefix(entry, config.EnvDataDir+"=")
			})
			dataDir := filepath.Join(configHome, "Fugue")
			if runtime.GOOS == "darwin" && kind == probeGoHost {
				dataDir = filepath.Join(home, "Library", "Application Support", "Fugue")
				// A real home has it; the host creates its own directory only.
				if err := os.MkdirAll(filepath.Dir(dataDir), 0o700); err != nil {
					t.Fatalf("make the config directory: %v", err)
				}
			}
			awaitServing(t, spawnHost(t, kind, s), dataDir)
			if info, err := os.Stat(dataDir); err != nil || info.Mode().Perm() != 0o700 {
				t.Errorf("the data directory: %v (%v), want 0700", info, err)
			}
		})
	}
}

// assertSymlinkedDataDir requires each host to refuse a data directory that is
// itself a symlink.
func assertSymlinkedDataDir(t *testing.T) {
	t.Helper()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			s := newScratch(t, kind, "")
			link := s.dataDir + "-link"
			if err := os.Symlink(s.dataDir, link); err != nil {
				t.Fatalf("symlink: %v", err)
			}
			s.setEnv(config.EnvDataDir, link)
			if code := exitCodeOf(t, spawnHost(t, kind, s)); code != exitFailure {
				t.Errorf("exit code %d on a symlinked data directory, want %d", code, exitFailure)
			}
		})
	}
}

// assertRustExitsWithClosedStderr reports a bad configuration to a pipe nobody
// reads: the host must still exit with its failure code, not panic.
func assertRustExitsWithClosedStderr(t *testing.T) {
	t.Helper()
	read, write, err := os.Pipe()
	if err != nil {
		t.Fatalf("pipe: %v", err)
	}
	contractCloseQuietly(read)
	defer contractCloseQuietly(write)
	cmd := procCommand(t, coreBinary(t, "fugue-hostd"))
	cmd.Env = []string{config.EnvDataDir + "=not-absolute"}
	cmd.Stderr = write
	if code := exitCodeOf(t, startProc(t, cmd)); code != exitFailure {
		t.Errorf("exit code %d with a closed stderr, want %d", code, exitFailure)
	}
}
