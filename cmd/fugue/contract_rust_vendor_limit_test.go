package main

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// fugue-hostd raises its open file limit as it starts and gives its children the
// one it was started with, as the Go runtime does (FUG-659).

const (
	flagLimit   = "contract-limit-flag"
	answerLimit = "contract-limit"
)

// publishLimit has a shell the scripted vendor starts say how many files it may
// hold. The Go runtime of the vendor hands a child the limit the vendor itself
// was started with.
func publishLimit() {
	ctx, cancel := context.WithTimeout(context.Background(), testutil.HangTimeout)
	out, err := exec.CommandContext(ctx, "/bin/sh", "-c", "ulimit -Sn").Output()
	cancel()
	if err != nil {
		os.Exit(1)
	}
	publish(answerLimit, strings.TrimSpace(string(out)))
}

func TestRustContractVendorKeepsTheOpenFileLimitOfTheHost(t *testing.T) {
	t.Parallel()
	bin := coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	seedFlag(flagLimit)(t, s.dataDir)
	// The shell lowers the limit and becomes the host.
	cmd := procCommand(t, "/bin/sh", "-c", `ulimit -Sn 512 && exec "$0" serve`, bin)
	cmd.Env = s.env
	p := startProc(t, cmd)
	vendors := unlockedVendors(t, p, s)
	started := startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)
	if _, err := vendors.StartSession(t.Context(), connect.NewRequest(started)); err != nil {
		t.Fatalf("start: %v", err)
	}
	raw, err := os.ReadFile(filepath.Clean(filepath.Join(filepath.Dir(s.dataDir), answerLimit)))
	if err != nil {
		t.Fatalf("the vendor published no limit: %v", err)
	}
	if got := strings.TrimSpace(string(raw)); got != "512" {
		t.Errorf("the vendor was started with %s open files, the host with 512", got)
	}
}
