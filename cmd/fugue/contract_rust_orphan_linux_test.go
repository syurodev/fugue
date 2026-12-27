package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// What a vendor detaches without a scope stays known to fugue-hostd on Linux
// (FUG-655). The Go host does not see it, so there is nothing to compare with.
// The scratch environment has no systemd, so no host here makes a scope.

// orphanOf starts a session whose vendor detaches a process, and returns that
// process. flags are the flag files its vendor finds.
func orphanOf(t *testing.T, flags ...string) (*proc, scratch, vendorsv1connect.VendorServiceClient, string, int) {
	t.Helper()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	seedOneSession(t, s.dataDir)
	for _, flag := range flags {
		if err := os.WriteFile(filepath.Join(filepath.Dir(s.dataDir), flag), nil, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	p := spawnHost(t, probeRustHost, s)
	vendors := unlockedVendors(t, p, s)
	started, err := vendors.StartSession(t.Context(), connect.NewRequest(
		startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
	if err != nil {
		t.Fatalf("start: %v", err)
	}
	id := started.Msg.GetSession().GetSessionId()
	send := &vendorsv1.SendRequest{CommandId: "detach", SessionId: id, Text: contractDetaches}
	if _, err := vendors.Send(t.Context(), connect.NewRequest(send)); err != nil {
		t.Fatalf("send: %v", err)
	}
	pid := publishedPID(t, s, orphanPIDFile)
	var answer string
	testutil.Poll(t, "the orphan's hello", func() bool {
		raw, err := os.ReadFile(filepath.Clean(filepath.Join(filepath.Dir(s.dataDir), orphanHello)))
		line, whole := strings.CutSuffix(string(raw), "\n")
		answer = line
		return err == nil && whole
	})
	if answer != connect.CodePermissionDenied.String() {
		t.Errorf("the host answered a process its vendor detached: %s", answer)
	}
	return p, s, vendors, id, pid
}

func closeSession(t *testing.T, vendors vendorsv1connect.VendorServiceClient, id string) {
	t.Helper()
	req := &vendorsv1.CloseSessionRequest{CommandId: contractCloseCommand, SessionId: id}
	if _, err := vendors.CloseSession(t.Context(), connect.NewRequest(req)); err != nil {
		t.Fatalf("close: %v", err)
	}
}

// gone is true once no process, not even an unreaped one, has the number.
func gone(pid int) bool { return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) }

// procStat is the state and the start time of pid, both empty once no process has
// the number.
func procStat(pid int) (state, start string) {
	raw, err := os.ReadFile(filepath.Join("/proc", strconv.Itoa(pid), "stat"))
	if err != nil {
		return "", ""
	}
	line := string(raw)
	fields := strings.Fields(line[strings.LastIndexByte(line, ')')+1:])
	if len(fields) < 20 {
		return "", ""
	}
	return fields[0], fields[19]
}

// runs is true while pid runs: neither gone nor a zombie.
func runs(pid int) bool {
	state, _ := procStat(pid)
	return state != "" && state != "Z" && state != "X"
}

// endWithTheTest kills the process that is pid now when the test ends, if it is
// still that one.
func endWithTheTest(t *testing.T, pid int) {
	t.Helper()
	_, started := procStat(pid)
	t.Cleanup(func() {
		if _, now := procStat(pid); now != "" && now == started {
			if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
				t.Logf("kill what was left running: %v", err)
			}
		}
	})
}

// closeAndAwait closes the session and waits until the host has done it.
func closeAndAwait(t *testing.T, vendors vendorsv1connect.VendorServiceClient, id string) {
	t.Helper()
	awaitOnlySession(t, vendors, "ready")
	closeSession(t, vendors, id)
	testutil.Poll(t, "the session to be closed", func() bool { return onlySession(t, vendors).GetState() == "closed" })
}

func terminateCleanly(t *testing.T, p *proc) {
	t.Helper()
	terminate(t, p)
	if code := exitCodeOf(t, p); code != exitOK {
		t.Errorf("the host exited %d: %s", code, p.stderr.String())
	}
}

func TestRustContractDetachedProcessEndsWithItsSession(t *testing.T) {
	t.Parallel()
	_, _, vendors, id, pid := orphanOf(t)
	closeAndAwait(t, vendors, id)
	// Gone and reaped, while the host that adopted it runs on.
	testutil.Poll(t, "the detached process to be gone", func() bool { return gone(pid) })
}

func TestRustContractDetachedProcessDoesNotOutliveTheHost(t *testing.T) {
	t.Parallel()
	// Without its vendor's environment no session is known to be its own: only
	// the host's end reaches it.
	t.Run("one signal", func(t *testing.T) {
		t.Parallel()
		p, _, vendors, id, pid := orphanOf(t, flagBare)
		endWithTheTest(t, pid)
		closeAndAwait(t, vendors, id)
		if !runs(pid) {
			t.Fatal("a session's close reached a process that is not known to be its own")
		}
		terminateCleanly(t, p)
		testutil.Poll(t, "the detached process to be gone", func() bool { return gone(pid) })
	})
	t.Run("a second signal", func(t *testing.T) {
		t.Parallel()
		// The stubborn vendor holds the drain open until the second signal.
		p, s, _, _, pid := orphanOf(t, flagBare, flagStubborn)
		endWithTheTest(t, pid)
		stopAndRequireGone(t, p, s, 2)
		testutil.Poll(t, "the detached process to be gone", func() bool { return gone(pid) })
	})
}

// contractDetachOwn is the gh of the test below. It leaves a program running that
// no read of the process table can find under the gh: it moves to the group of
// its parent, the host's, and starts the program as a child of that parent. So
// neither a group nor a parent links the two at any moment. Behind a double fork
// there is a moment in which a read finds them linked, and the stop of the command
// then ends the program (FUG-680).
func contractDetachOwn(published string) {
	if err := detachOwn(published); err != nil {
		os.Exit(1)
	}
}

func detachOwn(published string) error {
	group, err := syscall.Getpgid(os.Getppid())
	if err != nil {
		return fmt.Errorf("read the group of the parent: %w", err)
	}
	if err := syscall.Setpgid(0, group); err != nil {
		return fmt.Errorf("join the group of the parent: %w", err)
	}
	program := exec.CommandContext(context.Background(), "/bin/sleep", "120")
	program.SysProcAttr = &syscall.SysProcAttr{Cloneflags: syscall.CLONE_PARENT, Setsid: true}
	if err := program.Start(); err != nil {
		return fmt.Errorf("start the program: %w", err)
	}
	number := strconv.Itoa(program.Process.Pid) + "\n"
	if err := os.WriteFile(filepath.Clean(published), []byte(number), 0o600); err != nil { // #nosec G703 -- the test below names the file
		return fmt.Errorf("publish the program: %w", err)
	}
	return nil
}

// What one of the host's own commands detaches, a gh here, is not a vendor's: the
// host's end leaves it running. What the end of the command itself leaves is in
// the process crate's tests.
func TestRustContractDetachedProcessOfGhOutlivesTheHost(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	seedTracker(t, s.dataDir)
	home := filepath.Dir(s.dataDir)
	const published = "gh-orphan"
	exe, err := os.Executable()
	if err != nil {
		t.Fatalf("find the test binary: %v", err)
	}
	// The host runs gh several times: one program is enough. The race detector
	// would hold each exit for a second.
	number := filepath.Join(home, published)
	script := "#!/bin/sh\n[ -e '" + number + "' ] || GORACE=atexit_sleep_ms=0 exec '" +
		exe + "' " + contractDetachOwnArg + " '" + number + "'\n"
	testutil.WriteExecutable(t, filepath.Join(home, "b", "gh"), []byte(script))

	p := spawnHost(t, probeRustHost, s)
	refreshOneItem(t, p, s)
	pid := publishedPID(t, s, published)
	endWithTheTest(t, pid)
	terminateCleanly(t, p)
	if !runs(pid) {
		t.Error("the host's end reached what its own command detached")
	}
}
