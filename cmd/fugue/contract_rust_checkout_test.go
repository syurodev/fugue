package main

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// The branch and linked worktree a session records as it starts (FUG-621 part 4):
// the same checkouts on both hosts, git's own.

func checkoutCases() []contractCase {
	return []contractCase{{name: "the branch and worktree of a session", seed: seedCheckout, run: runCheckout, stored: goView}}
}

func seedCheckout(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	initGitRepo(t, filepath.Join(filepath.Dir(dataDir), "repo"))
}

// checkoutStart starts a session in the root and records the list and the tree
// with it in them.
func (h *contractHost) checkoutStart(conn *contractConn, step string) string {
	h.t.Helper()
	client := vendorsOf(conn)
	started := contractCall(h, step, client.StartSession, startOf(step, vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	if id == "" {
		h.t.Fatalf("the %s host started nothing: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	return id
}

func (h *contractHost) checkoutRead(conn *contractConn, step string) *vendorsv1.ListSessionsResponse {
	h.t.Helper()
	client := vendorsOf(conn)
	h.served(contractCall(h, step+" tree", client.ListSessionTree, treeOf(contractWorkspace)) == nil)
	return contractCall(h, step+" list", client.ListSessions, &vendorsv1.ListSessionsRequest{})
}

// checkoutClose closes id and waits until it is listed as closed. A case closes its sessions
// itself: a stop of the host closes the live ones in no fixed order.
func (h *contractHost) checkoutClose(conn *contractConn, step, id string) {
	h.t.Helper()
	client := vendorsOf(conn)
	h.served(contractCall(h, step, client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: step, SessionId: id}) == nil)
	testutil.Poll(h.t, "the session to be closed", func() bool {
		h.bounded()
		res, err := client.ListSessions(h.context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
		return err == nil && slices.ContainsFunc(res.Msg.GetSessions(), func(s *vendorsv1.VendorSession) bool {
			return s.GetSessionId() == id && s.GetState() == stateClosed
		})
	})
}

// onBranch checks what was listed: parity alone would also hold for two hosts
// that record nothing.
func (h *contractHost) onBranch(list *vendorsv1.ListSessionsResponse, id, branch string, linked bool) {
	h.t.Helper()
	for _, session := range list.GetSessions() {
		if session.GetSessionId() != id {
			continue
		}
		if session.GetBranch() != branch || (session.GetWorktreePath() != "") != linked {
			h.t.Fatalf("the %s host records branch %q and worktree %q", h.kind, session.GetBranch(), session.GetWorktreePath())
		}
		return
	}
	h.t.Fatalf("the %s host does not list the session", h.kind)
}

func runCheckout(h *contractHost) {
	home := filepath.Dir(h.dataDir)
	repo, main := filepath.Join(home, "repo"), filepath.Join(home, "main")
	conn, client := h.vendorClient()
	h.unlock(conn)

	first := h.checkoutStart(conn, "start in the main checkout")
	h.releaseInit(client)
	h.onBranch(h.checkoutRead(conn, "main checkout"), first, "main", false)

	// A resume keeps what the start read.
	h.checkoutClose(conn, "close", first)
	runGit(h.t, repo, "checkout", "-b", "feat/later")
	contractCall(h, "resume", client.ResumeSession, &vendorsv1.ResumeSessionRequest{
		CommandId: "checkout-resume", SessionId: first, WorkspaceId: contractWorkspace,
	})
	h.awaitState(client, "ready")
	h.onBranch(h.checkoutRead(conn, "resumed on another branch"), first, "main", false)

	// The root becomes a linked worktree of the repository, moved beside it.
	if err := os.Rename(repo, main); err != nil {
		h.t.Fatal(err)
	}
	runGit(h.t, main, "worktree", "add", "-b", "side", repo)
	linked := h.checkoutStart(conn, "start in a linked worktree")
	h.onBranch(h.checkoutRead(conn, "linked worktree"), linked, "side", true)

	runGit(h.t, repo, "checkout", "--detach")
	detached := h.checkoutStart(conn, "start on a detached HEAD")
	h.onBranch(h.checkoutRead(conn, "detached HEAD"), detached, "", true)

	h.checkoutClose(conn, "close the first", first)
	h.checkoutClose(conn, "close the linked", linked)
	h.checkoutClose(conn, "close the detached", detached)
}
