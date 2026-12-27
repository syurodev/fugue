package main

import (
	"errors"
	"path/filepath"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	vaultv1connect "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	workitemsv1 "github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workitems/v1/workitemsv1connect"
)

// A host lets a gh that runs go on for a while as it stops, and leaves none
// behind (FUG-628): the made-up one here would run for ten minutes.
func TestRustContractHostStopLeavesNoGhProcess(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeRustHost, "")
	seedTracker(t, s.dataDir)
	home := filepath.Dir(s.dataDir)
	const published = "gh-child"
	script := "#!/bin/sh\n/bin/sleep 600 &\necho $! >'" + filepath.Join(home, published) + "'\nwait\n"
	testutil.WriteExecutable(t, filepath.Join(home, "b", "gh"), []byte(script))

	p := spawnHost(t, probeRustHost, s)
	refreshOneItem(t, p, s)

	child := publishedPID(t, s, published)
	gone := func() bool { return errors.Is(syscall.Kill(child, 0), syscall.ESRCH) }
	t.Cleanup(func() {
		// A failed run must not leave the sleep of its own gh behind.
		if !t.Failed() || gone() {
			return
		}
		if err := syscall.Kill(child, syscall.SIGKILL); err != nil {
			t.Logf("kill what gh left behind: %v", err)
		}
	})
	terminate(t, p)
	if code := exitCodeOf(t, p); code != exitOK {
		t.Errorf("the host exited %d: %s", code, p.stderr.String())
	}
	testutil.Poll(t, "the child of gh to be gone", gone)
}

// refreshOneItem creates a work item and asks for its refresh, which runs gh.
func refreshOneItem(t *testing.T, p *proc, s scratch) {
	t.Helper()
	hc := probeHTTP(t, awaitServing(t, p, s.dataDir).SocketPath)
	hello := helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")
	if _, err := hostv1connect.NewHostServiceClient(hc, probeBaseURL).Hello(t.Context(), connect.NewRequest(hello)); err != nil {
		t.Fatalf("hello: %v", err)
	}
	unlock := unlockWith(cheapvault.MasterPassword)
	if _, err := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL).Unlock(t.Context(), connect.NewRequest(unlock)); err != nil {
		t.Fatalf("unlock: %v", err)
	}
	items := workitemsv1connect.NewWorkItemServiceClient(hc, probeBaseURL)
	created, err := items.CreateLocalWorkItem(t.Context(), connect.NewRequest(
		&workitemsv1.CreateLocalWorkItemRequest{CommandId: "create-stop", WorkspaceId: contractWorkspace, Title: "stop"}))
	if err != nil {
		t.Fatalf("create: %v", err)
	}
	refresh := &workitemsv1.RefreshWorkItemsRequest{ItemIds: []string{created.Msg.GetItem().GetItemId()}}
	if _, err := items.RefreshWorkItems(t.Context(), connect.NewRequest(refresh)); err != nil {
		t.Fatalf("refresh: %v", err)
	}
}
