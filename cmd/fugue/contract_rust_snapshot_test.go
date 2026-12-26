package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1/workspacev1connect"
)

// Turn snapshots (FUG-622): the same turn on both hosts records the same
// turn_diff item and secret notice, and serves the same baselines.

const (
	contractEdit    = "contract edit"
	turnKept        = "kept.txt"
	turnChanged     = "changed.txt"
	turnAdded       = "added.txt"
	turnIgnored     = ".env"
	turnLeaked      = "deploy.cfg"
	turnIgnoreRules = ".gitignore"
	turnDeleted     = "deleted.txt"
)

// editContractRepo is what the scripted vendor does in its working directory,
// which is the root of the session.
func editContractRepo() {
	// The key is put together here so that no scanner takes this file for one.
	key := "AKIA" + "Q7Z3M9K2P5R8T1WX"
	for name, content := range map[string]string{
		turnChanged: "one\ntwo\n",
		turnAdded:   "new\n",
		turnIgnored: "TOKEN=after\n",
		turnLeaked:  "aws_access_key_id = " + key + "\n",
	} {
		if err := os.WriteFile(name, []byte(content), 0o600); err != nil {
			os.Exit(exitFailure)
		}
	}
	if err := os.Remove(turnDeleted); err != nil {
		os.Exit(exitFailure)
	}
}

func seedTurnRepo(t *testing.T, dataDir string) {
	t.Helper()
	seedVendor(t, dataDir)
	repo := filepath.Join(filepath.Dir(dataDir), "repo")
	for name, content := range map[string]string{
		turnIgnoreRules: turnIgnored + "\n",
		turnKept:        "kept\n",
		turnChanged:     "one\n",
		turnIgnored:     "TOKEN=before\n",
		turnDeleted:     "was here\n",
	} {
		if err := os.WriteFile(filepath.Join(repo, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

// turnGaps is what the hosts answer for the baseline of a file that is not there: deleted by the turn,
// or not yet made. fugue-hostd looks a baseline up by the file's name, and has none for such a file;
// the Go host wants the file (ADR 0018).
func turnGaps() []contractGap {
	gap := func(step string) contractGap {
		return contractGap{
			step: step,
			goWant: `{"code":"not_found","details":[{"message":{"code":"workspace.file_not_found"},"type":"fugue.host.v1.ErrorDetail"}],` +
				`"message":"the file was not found in the workspace root"}`,
			rustWant: `{"message":{"status":"none"}}`,
		}
	}
	return []contractGap{
		gap("before the turn baseline of " + turnAdded),
		gap("after the turn baseline of " + turnDeleted),
		gap("when closed baseline of " + turnDeleted),
	}
}

func runTurnChanges(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", client.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	if id == "" {
		h.t.Fatalf("the %s host started nothing: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	h.releaseInit(client)
	files := workspacev1connect.NewWorkspaceServiceClient(conn.hc, probeBaseURL)
	baselines := func(when string) {
		for _, path := range []string{turnChanged, turnAdded, turnKept, turnIgnored, turnDeleted} {
			contractCall(h, when+" baseline of "+path, files.ReadTurnBaseline,
				&workspacev1.ReadTurnBaselineRequest{SessionId: id, WorkspaceId: contractWorkspace, RootName: rootRepo, Path: path})
		}
	}
	baselines("before the turn")
	contractCall(h, "send", client.Send, &vendorsv1.SendRequest{CommandId: "turn-send", SessionId: id, Text: contractEdit})
	h.awaitState(client, "ready")
	h.readSession(conn, "after the turn", id)
	baselines("after the turn")
	// Parity alone would also hold for two hosts that record nothing.
	start := contractCall(h, "the start of the changed file", files.ReadTurnBaseline,
		&workspacev1.ReadTurnBaselineRequest{SessionId: id, WorkspaceId: contractWorkspace, RootName: rootRepo, Path: turnChanged})
	if start.GetStatus() != "available" || start.GetContent() != "one" {
		h.t.Errorf("the %s host serves %q as the start of the changed file", h.kind, start.GetStatus())
	}
	if !strings.Contains(encoded(h.seen), "Possible secrets in lines added this turn") {
		h.t.Errorf("the %s host recorded no notice of the added key", h.kind)
	}
	contractCall(h, "close", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "turn-close", SessionId: id})
	h.awaitState(client, "closed")
	baselines("when closed")
}
