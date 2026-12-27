package main

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// A declared difference (FUG-666). A host killed outright leaves a session whose vendor is gone,
// but with no scope nothing proves that the rest of its tree is. Go resumes it on the next
// message. The Rust host leaves that to the user's Resume, and its composer and refusal say so.
// The scratch environment has no systemd, so no host here makes a scope.

const (
	leftoverRefusal = "The previous process has ended, but something it started may still be running. Press Resume to continue this session."
	leftoverLocked  = "Press Resume to continue this session."
)

// seedOneSession lets the vendor print its init line at once: the case holds no start.
func seedOneSession(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	if err := os.Remove(filepath.Join(filepath.Dir(dataDir), initReleasePipe)); err != nil && !errors.Is(err, fs.ErrNotExist) {
		t.Fatal(err)
	}
}

func onlySession(t *testing.T, vendors vendorsv1connect.VendorServiceClient) *vendorsv1.VendorSession {
	t.Helper()
	res, err := vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	if err != nil || len(res.Msg.GetSessions()) != 1 {
		t.Fatalf("list: %v", err)
	}
	return res.Msg.GetSessions()[0]
}

func awaitOnlySession(t *testing.T, vendors vendorsv1connect.VendorServiceClient, state string) {
	t.Helper()
	testutil.Poll(t, "the session to be "+state, func() bool {
		s := onlySession(t, vendors)
		return s.GetState() == state && s.GetResumable()
	})
}

// killedMidSession starts a session, kills the host outright and starts another one over the
// same data, once the vendor the first one left is gone.
func killedMidSession(t *testing.T, kind string) (vendorsv1connect.VendorServiceClient, vendorsv1connect.ComposerServiceClient, string) {
	t.Helper()
	coreBinary(t, "fugue-hostd")
	s := newScratch(t, kind, "")
	seedOneSession(t, s.dataDir)
	first := spawnHost(t, kind, s)
	vendors := unlockedVendors(t, first, s)
	started, err := vendors.StartSession(t.Context(), connect.NewRequest(
		startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
	if err != nil {
		t.Fatalf("start: %v", err)
	}
	id := started.Msg.GetSession().GetSessionId()
	send := &vendorsv1.SendRequest{CommandId: "send-1", SessionId: id, Text: contractReply}
	if _, err := vendors.Send(t.Context(), connect.NewRequest(send)); err != nil {
		t.Fatalf("send: %v", err)
	}
	awaitOnlySession(t, vendors, "ready")
	if err := first.cmd.Process.Kill(); err != nil {
		t.Fatalf("kill the host: %v", err)
	}
	// The error is the signal that ended it.
	_ = first.wait(t)
	pid := storedPID(t, s.dataDir)
	testutil.Poll(t, "the vendor to end with its input", func() bool { return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) })
	// The killed host left its file behind: without it, what is awaited is the next host's own.
	if err := os.Remove(filepath.Join(s.dataDir, "host.json")); err != nil {
		t.Fatalf("remove host.json: %v", err)
	}

	second := spawnHost(t, kind, s)
	vendors = unlockedVendors(t, second, s)
	awaitOnlySession(t, vendors, "detached")
	return vendors, composerOn(t, second, s), id
}

// composerOn is the composer service of the host p, on a connection of its own.
func composerOn(t *testing.T, p *proc, s scratch) vendorsv1connect.ComposerServiceClient {
	t.Helper()
	hc := probeHTTP(t, awaitServing(t, p, s.dataDir).SocketPath)
	hello := helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")
	if _, err := hostv1connect.NewHostServiceClient(hc, probeBaseURL).Hello(t.Context(), connect.NewRequest(hello)); err != nil {
		t.Fatalf("hello: %v", err)
	}
	return vendorsv1connect.NewComposerServiceClient(hc, probeBaseURL)
}

// storedPID is the process the killed host recorded for its one session.
func storedPID(t *testing.T, dataDir string) int {
	t.Helper()
	store, done := goVendor(t, dataDir)
	defer done()
	sessions, _, err := store.SessionList(t.Context())
	if err != nil || len(sessions) != 1 || sessions[0].ProcessPID <= 0 {
		t.Fatalf("SessionList: %d sessions, %v", len(sessions), err)
	}
	return int(sessions[0].ProcessPID)
}

// refusedAs is the code and the user's sentence of a refusal.
func refusedAs(t *testing.T, err error) (string, string) {
	t.Helper()
	var failed *connect.Error
	if !errors.As(err, &failed) {
		t.Fatalf("not a refusal: %v", err)
	}
	for _, detail := range failed.Details() {
		if value, valueErr := detail.Value(); valueErr == nil {
			if d, ok := value.(*hostv1.ErrorDetail); ok {
				return d.GetCode(), d.GetUserMessage()
			}
		}
	}
	t.Fatalf("a refusal without a detail: %v", err)
	return "", ""
}

func TestRustContractLeftoverSessionAsksForResume(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{probeGoHost, probeRustHost} {
		t.Run(kind, func(t *testing.T) {
			t.Parallel()
			vendors, composer, id := killedMidSession(t, kind)
			state, err := composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{SessionId: id}))
			if err != nil {
				t.Fatalf("composer: %v", err)
			}
			send := &vendorsv1.SendRequest{CommandId: "send-2", SessionId: id, Text: contractReply}
			_, sent := vendors.Send(t.Context(), connect.NewRequest(send))
			if kind == probeGoHost {
				if !state.Msg.GetSendResumes() || sent != nil {
					t.Fatalf("Go no longer resumes on a send: offered %v, %v", state.Msg.GetSendResumes(), sent)
				}
				return
			}
			if state.Msg.GetSendResumes() || state.Msg.GetBlockedReason() != leftoverLocked {
				t.Errorf("the composer offers %v and says %q", state.Msg.GetSendResumes(), state.Msg.GetBlockedReason())
			}
			if sent == nil {
				t.Fatal("a message resumed the session")
			}
			if code, said := refusedAs(t, sent); code != "vendor.session_state" || said != leftoverRefusal {
				t.Errorf("refused %s %q", code, said)
			}
			resume := &vendorsv1.ResumeSessionRequest{CommandId: "resume-1", SessionId: id}
			if _, err := vendors.ResumeSession(t.Context(), connect.NewRequest(resume)); err != nil {
				t.Fatalf("resume: %v", err)
			}
			again := &vendorsv1.SendRequest{CommandId: "send-3", SessionId: id, Text: contractReply}
			if _, err := vendors.Send(t.Context(), connect.NewRequest(again)); err != nil {
				t.Fatalf("send after the resume: %v", err)
			}
		})
	}
}
