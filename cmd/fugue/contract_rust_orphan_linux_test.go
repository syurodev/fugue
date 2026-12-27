package main

import (
	"errors"
	"os"
	"path/filepath"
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

func TestRustContractDetachedProcessEndsWithItsSession(t *testing.T) {
	t.Parallel()
	_, _, vendors, id, pid := orphanOf(t)
	awaitOnlySession(t, vendors, "ready")
	closeSession(t, vendors, id)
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
		awaitOnlySession(t, vendors, "ready")
		closeSession(t, vendors, id)
		if gone(pid) {
			t.Fatal("a session's close reached a process that is not known to be its own")
		}
		terminate(t, p)
		if code := exitCodeOf(t, p); code != exitOK {
			t.Errorf("the host exited %d: %s", code, p.stderr.String())
		}
		testutil.Poll(t, "the detached process to be gone", func() bool { return gone(pid) })
	})
	t.Run("a second signal", func(t *testing.T) {
		t.Parallel()
		// The stubborn vendor holds the drain open until the second signal.
		p, s, _, _, pid := orphanOf(t, flagBare, flagStubborn)
		stopAndRequireGone(t, p, s, 2)
		testutil.Poll(t, "the detached process to be gone", func() bool { return gone(pid) })
	})
}
