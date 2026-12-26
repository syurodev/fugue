package main

import (
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

// TestRustHostWayBackSnapshots: both hosts take turn snapshots in the same
// shadow repository, one after the other, and a restore leaves it where it is.
func TestRustHostWayBackSnapshots(t *testing.T) {
	t.Parallel()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, probeGoHost, "")
	seedTurnRepo(t, s.dataDir)

	first := turnOn(t, probeGoHost, s, "a")
	if len(first) != 1 {
		t.Fatalf("the shadow repositories after a turn on the Go host: %q", first)
	}
	if got := turnOn(t, probeRustHost, s, "b"); !slices.Equal(got, first) {
		t.Errorf("after fugue-hostd the shadow repositories are %q, want %q", got, first)
	}
	if got := turnOn(t, probeGoHost, s, "c"); !slices.Equal(got, first) {
		t.Errorf("back on the Go host they are %q, want %q", got, first)
	}

	code, listed := restoreBackup(t, s)
	name, _, _ := strings.Cut(listed, " ")
	if code != exitOK || !strings.HasPrefix(name, "pre-rust-") {
		t.Fatalf("the list of backups: exit %d, %q", code, listed)
	}
	restored(t, s, name)
	if got := turnOn(t, probeGoHost, s, "d"); !slices.Equal(got, first) {
		t.Errorf("after the restore they are %q, want %q", got, first)
	}
}

// turnOn runs one turn that changes files on a host of kind, requires that the
// host serves what a changed file held before it, and returns the shadow
// repositories there are once the host has stopped.
func turnOn(t *testing.T, kind string, s scratch, command string) []string {
	t.Helper()
	home := filepath.Dir(s.dataDir)
	rewindTurnRepo(t, filepath.Join(home, "repo"))
	p := spawnHost(t, kind, s)
	hc := joinHost(t, awaitServing(t, p, s.dataDir).SocketPath, hostv1.ClientKind_CLIENT_KIND_APP)
	vaults := vaultv1connect.NewVaultServiceClient(hc, probeBaseURL)
	if _, err := vaults.Unlock(t.Context(), connect.NewRequest(unlockWith(cheapvault.MasterPassword))); err != nil {
		t.Fatalf("unlock the %s host: %v", kind, err)
	}
	session := startTurnSession(t, kind, hc, command)
	session.releaseInit(home)
	send := &vendorsv1.SendRequest{CommandId: command + "-send", SessionId: session.id, Text: contractEdit}
	if _, err := session.client.Send(t.Context(), connect.NewRequest(send)); err != nil {
		t.Fatalf("send on the %s host: %v", kind, err)
	}
	session.await("the turn to end", func(v *vendorsv1.VendorSession) bool { return v.GetState() == "ready" })
	files := workspacev1connect.NewWorkspaceServiceClient(hc, probeBaseURL)
	held, err := files.ReadTurnBaseline(t.Context(), connect.NewRequest(&workspacev1.ReadTurnBaselineRequest{
		SessionId: session.id, WorkspaceId: contractWorkspace, RootName: rootRepo, Path: turnChanged,
	}))
	if err != nil {
		t.Fatalf("the baseline on the %s host: %v", kind, err)
	}
	if held.Msg.GetStatus() != "available" || held.Msg.GetContent() != "one" {
		t.Errorf("the %s host serves %q (%q) as the start of the changed file", kind, held.Msg.GetContent(), held.Msg.GetStatus())
	}
	session.close(command)
	stopHost(t, p)
	return shadowRepositories(t, s.dataDir)
}

// rewindTurnRepo puts the directory back as it was before a turn, so that the
// next one changes the same files.
func rewindTurnRepo(t *testing.T, repo string) {
	t.Helper()
	for name, content := range map[string]string{turnChanged: "one\n", turnIgnored: "TOKEN=before\n"} {
		if err := os.WriteFile(filepath.Join(repo, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range []string{turnAdded, turnLeaked} {
		if err := os.RemoveAll(filepath.Join(repo, name)); err != nil {
			t.Fatal(err)
		}
	}
}

// turnSession is the session of one turn, on a host that also has those of the
// earlier turns.
type turnSession struct {
	t        *testing.T
	kind, id string
	client   vendorServiceClient
}

func startTurnSession(t *testing.T, kind string, hc *http.Client, command string) turnSession {
	t.Helper()
	client := vendorsOf(&contractConn{hc: hc})
	started, err := client.StartSession(t.Context(),
		connect.NewRequest(startOf(command+"-start", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
	if err != nil {
		t.Fatalf("start on the %s host: %v", kind, err)
	}
	return turnSession{t: t, kind: kind, id: started.Msg.GetSession().GetSessionId(), client: client}
}

func (s turnSession) await(what string, holds func(*vendorsv1.VendorSession) bool) {
	s.t.Helper()
	testutil.Poll(s.t, what+" on the "+s.kind+" host", func() bool {
		res, err := s.client.ListSessions(s.t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
		return err == nil && slices.ContainsFunc(res.Msg.GetSessions(), func(v *vendorsv1.VendorSession) bool {
			return v.GetSessionId() == s.id && holds(v)
		})
	})
}

// releaseInit has the scripted vendor print its init line, as
// contractHost.releaseInit does for a host with one session.
func (s turnSession) releaseInit(home string) {
	s.t.Helper()
	pipe := filepath.Join(home, initReleasePipe)
	testutil.Poll(s.t, "the vendor to wait for its release", func() bool {
		f, err := os.OpenFile(filepath.Clean(pipe), os.O_WRONLY|syscall.O_NONBLOCK, 0)
		return err == nil && f.Close() == nil
	})
	s.await("the session to be resumable", (*vendorsv1.VendorSession).GetResumable)
}

func (s turnSession) close(command string) {
	s.t.Helper()
	req := &vendorsv1.CloseSessionRequest{CommandId: command + "-close", SessionId: s.id}
	if _, err := s.client.CloseSession(s.t.Context(), connect.NewRequest(req)); err != nil {
		s.t.Fatalf("close on the %s host: %v", s.kind, err)
	}
	s.await("the session to be closed", func(v *vendorsv1.VendorSession) bool { return v.GetState() == "closed" })
}

func shadowRepositories(t *testing.T, dataDir string) []string {
	t.Helper()
	entries, err := os.ReadDir(filepath.Join(dataDir, "snapshots"))
	if err != nil {
		t.Fatalf("list the shadow repositories: %v", err)
	}
	names := make([]string, 0, len(entries))
	for _, entry := range entries {
		names = append(names, entry.Name())
	}
	return names
}
