package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/workspace"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// VendorService (FUG-621): a session of a scripted vendor on both hosts. The Go
// host runs this test binary as its vendor, fugue-hostd finds a script named
// claude on its PATH that runs it, so no vendor and no model is ever asked.

const (
	contractReply     = "contract reply"
	contractHold      = "contract hold"
	contractWorkspace = "contract-ws-1"
	// The command ids of the one interrupt and the one close a case sends.
	contractStop         = "stop-1"
	contractCloseCommand = "close-1"
)

// contractVendorLine plays the lines of the contract cases. holding is set while
// a turn waits for its interrupt.
func contractVendorLine(line string, holding *bool) bool {
	const ended = `","stop_reason":"end_turn","num_turns":1,"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}`
	switch {
	case *holding && isControlRequestLine(line) && strings.Contains(line, `"subtype":"interrupt"`):
		*holding = false
		emitFailureUXLine(`{"type":"result","subtype":"error_during_execution","is_error":true,"result":"stopped` + ended)
	case isControlRequestLine(line):
		return false
	case takeSteered(line), cutShort(line, holding), speakAlone(line, holding), playContractAsk(line, holding):
	case strings.Contains(line, contractReply):
		// The id of the fake message comes from the length of its text, and the store
		// refuses a second item of one id: each prompt ends in its own words.
		_, rest, _ := strings.Cut(line, contractReply)
		words, _, _ := strings.Cut(rest, `"`)
		emitFailureUXText("the reply" + words)
		emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"the reply` + ended)
	case playProcessLine(line, ended), playSessionToolsLine(line, ended):
	case strings.Contains(line, contractEdit):
		waitBeforeEditing(line)
		editContractRepo()
		emitFailureUXText("edited")
		emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"edited` + ended)
	case strings.Contains(line, contractHold):
		*holding = true
	default:
		return playContractTracker(line)
	}
	return true
}

// playProcessLine plays a line that has the vendor start a process, and reports
// whether it was one; ended closes its result.
func playProcessLine(line, ended string) bool {
	var reply string
	switch {
	case strings.Contains(line, contractDetaches):
		detachFromVendor()
		reply = "detached"
	case strings.Contains(line, contractKnocks):
		knockFromAChild(answerTurn)
		reply = "knocked"
	default:
		return false
	}
	emitFailureUXText(reply)
	emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"` + reply + ended)
	return true
}

// playSessionToolsLine plays a line of the session tool cases (FUG-657) and
// reports whether it was one; ended closes its result.
func playSessionToolsLine(line, ended string) bool {
	var reply string
	switch {
	case strings.Contains(line, contractExclusive):
		reply = playExclusive(line)
	case strings.Contains(line, contractMemoryTools):
		playMemoryTools(line)
		reply = memoryReply(line)
	case strings.Contains(line, contractBridgeCard):
		probeBridgeCard()
		reply = "carded"
	case strings.Contains(line, contractSessionTools):
		probeSessionTools()
		reply = "probed"
	default:
		return false
	}
	emitFailureUXText(reply)
	emitFailureUXLine(`{"type":"result","subtype":"success","is_error":false,"result":"` + reply + ended)
	return true
}

func vendorCases() []contractCase {
	return append(accountSessionCases(), []contractCase{
		{name: "vendor refusals", seed: seedVendor, run: runVendorRefusals},
		{name: "a vendor process is no client", seed: seedFlag(flagKnock), run: runVendorKnock, stored: goView},
		{name: "a vendor session", seed: seedVendor, run: runVendorSession, stored: goView},
		{name: "vendor control refusals", seed: seedVendor, run: runVendorControlRefusals},
		{
			name: "vendor controls", seed: seedFlag(flagControls), run: runVendorControls, stored: steeredView,
			gaps: []contractGap{steeredGap("controlled")},
		},
		{name: "a turn that changes files", seed: seedTurnRepo, run: runTurnChanges, stored: goView, gaps: turnGaps()},
	}...)
}

// seedVendor stores a keyring and a workspace with one root, and puts the
// scripted claude on the PATH of the host.
func seedVendor(t *testing.T, dataDir string) {
	t.Helper()
	seedKeyring(t, dataDir)
	home := filepath.Dir(dataDir)
	repo := filepath.Join(home, "repo")
	if err := os.Mkdir(repo, 0o700); err != nil {
		t.Fatal(err)
	}
	db := openGoStore(t, dataDir)
	fugueHome := filepath.Join(home, "f")
	paths := workspace.Paths{FugueHome: fugueHome, WorkspacesDir: filepath.Join(fugueHome, "workspaces"), DataDir: dataDir}
	service := workspace.NewService(paths, db.DB(), secretsClock(), ids.NewSequence("contract-ws"))
	made, err := service.CreateWorkspace(t.Context(), workspace.CreateWorkspaceRequest{
		Name: "contract", HomeDir: filepath.Join(home, "h"), Roots: []workspace.RootSpec{{Name: rootRepo, Path: repo, Access: workspace.AccessReadWrite}},
	})
	if err != nil {
		t.Fatalf("CreateWorkspace: %v", err)
	}
	if made.ID != contractWorkspace {
		t.Fatalf("the workspace is %q", made.ID)
	}
	closeGoStore(t, db)
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	// auth is not an argument of the fake: it would run the tests.
	script := "#!/bin/sh\nif [ \"$1\" = auth ]; then exit 1; fi\nexec " + strconv.Quote(exe) + " \"$@\"\n"
	testutil.WriteExecutable(t, filepath.Join(home, "b", "claude"), []byte(script))
	// The Go host finds git on its PATH only, so the turns of both hosts get it there.
	git, err := exec.LookPath("git")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(git, filepath.Join(home, "b", "git")); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(home, initReleasePipe), 0o600); err != nil {
		t.Fatal(err)
	}
}

type vendorServiceClient = vendorsv1connect.VendorServiceClient

func vendorsOf(conn *contractConn) vendorServiceClient {
	return vendorsv1connect.NewVendorServiceClient(conn.hc, probeBaseURL)
}

func (h *contractHost) vendorClient() (*contractConn, vendorServiceClient) {
	h.t.Helper()
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	return conn, vendorsOf(conn)
}

func startOf(command string, vendor vendorsv1.Vendor, workspaceID string) *vendorsv1.StartSessionRequest {
	return &vendorsv1.StartSessionRequest{CommandId: command, Vendor: vendor, WorkspaceId: workspaceID}
}

func (h *contractHost) unlock(conn *contractConn) {
	h.t.Helper()
	vaults := vaultv1connect.NewVaultServiceClient(conn.hc, probeBaseURL)
	contractCall(h, "unlock", vaults.Unlock, unlockWith(cheapvault.MasterPassword))
}

const unknownSession = "nobody"

func runVendorRefusals(h *contractHost) {
	unhelloed := vendorsv1connect.NewVendorServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "list before hello", unhelloed.ListSessions, &vendorsv1.ListSessionsRequest{})
	conn, client := h.vendorClient()
	claude := vendorsv1.Vendor_VENDOR_CLAUDE
	contractCall(h, "list", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	contractCall(h, "start while locked", client.StartSession, startOf("c1", claude, contractWorkspace))
	h.unlock(conn)
	contractCall(h, "start without a command id", client.StartSession, startOf("", claude, contractWorkspace))
	contractCall(h, "start of no vendor", client.StartSession, startOf("c2", vendorsv1.Vendor_VENDOR_UNSPECIFIED, contractWorkspace))
	contractCall(h, "start in no workspace", client.StartSession, startOf("c3", claude, "no-such-workspace"))
	contractCall(h, "send without a command id", client.Send, &vendorsv1.SendRequest{SessionId: unknownSession, Text: "x"})
	contractCall(h, "send to nobody", client.Send, &vendorsv1.SendRequest{CommandId: "s1", SessionId: unknownSession, Text: "x"})
	contractCall(h, "send of nothing", client.Send, &vendorsv1.SendRequest{CommandId: "s2", SessionId: unknownSession})
	contractCall(h, "interrupt of nobody", client.Interrupt, &vendorsv1.InterruptRequest{CommandId: "i1", SessionId: unknownSession})
	contractCall(h, "close of nobody", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "x1", SessionId: unknownSession})
	contractCall(h, "resume of nobody", client.ResumeSession, &vendorsv1.ResumeSessionRequest{CommandId: "r1", SessionId: unknownSession})
}

// awaitState waits until the one session of the host is in state.
func (h *contractHost) awaitState(client vendorsv1connect.VendorServiceClient, state string) {
	h.t.Helper()
	testutil.Poll(h.t, "the session to be "+state, func() bool {
		h.bounded()
		res, err := client.ListSessions(h.context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
		return err == nil && len(res.Msg.GetSessions()) == 1 && res.Msg.GetSessions()[0].GetState() == state
	})
}

func runVendorSession(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	started := contractCall(h, "start", client.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	if id == "" {
		h.t.Fatalf("the %s host started nothing: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	contractCall(h, "start again", client.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	h.releaseInit(client)
	send := func(step, command, text string) {
		contractCall(h, step, client.Send, &vendorsv1.SendRequest{CommandId: command, SessionId: id, Text: text})
	}
	send("send", "send-1", contractReply)
	h.awaitState(client, "ready")
	send("send again", "send-1", contractReply)
	send("the same command for another message", "send-1", "other")
	contractCall(h, "interrupt with no turn", client.Interrupt, &vendorsv1.InterruptRequest{CommandId: "stop-0", SessionId: id})
	send("send and hold", "send-2", contractHold)
	contractCall(h, "interrupt", client.Interrupt, &vendorsv1.InterruptRequest{CommandId: contractStop, SessionId: id})
	h.awaitState(client, "ready")
	contractCall(h, "list while live", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	h.readSession(conn, "live", id)
	contractCall(h, "close", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: contractCloseCommand, SessionId: id})
	h.awaitState(client, "closed")
	contractCall(h, "list when closed", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	send("send again when closed", "send-1", contractReply)
	// A message to a closed session starts it again.
	send("send when closed", "send-3", contractReply+" after the close")
	h.awaitState(client, "ready")
	contractCall(h, "list when resumed by a send", client.ListSessions, &vendorsv1.ListSessionsRequest{})
	contractCall(h, "resume of a live session", client.ResumeSession, &vendorsv1.ResumeSessionRequest{
		CommandId: "resume-0", SessionId: id, WorkspaceId: contractWorkspace,
	})
	contractCall(h, "close again", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "close-2", SessionId: id})
	h.awaitState(client, "closed")
	contractCall(h, "resume", client.ResumeSession, &vendorsv1.ResumeSessionRequest{
		CommandId: "resume-1", SessionId: id, WorkspaceId: contractWorkspace,
	})
	h.awaitState(client, "ready")
	contractCall(h, "list when resumed", client.ListSessions, &vendorsv1.ListSessionsRequest{})
}

// readSession records the topic of the list, the transcript of id and its rows.
func (h *contractHost) readSession(conn *contractConn, step, id string) {
	h.t.Helper()
	list := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "vendor-sessions"})
	h.record(step+" list topic", list.next())
	transcripts := transcriptv1connect.NewTranscriptServiceClient(conn.hc, probeBaseURL)
	contractCall(h, step+" rows", transcripts.TranscriptRows, &transcriptv1.TranscriptRowsRequest{SessionId: id})
	page := contractCall(h, step+" page", transcripts.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: id})
	// The content is bytes, which the recording would hold encoded: read here and opened.
	for i, entry := range page.GetEntries() {
		res, err := transcripts.TranscriptItem(h.context(), connect.NewRequest(
			&transcriptv1.TranscriptItemRequest{SessionId: id, ItemId: entry.GetItemId()}))
		if err != nil {
			h.t.Fatalf("item: %v", err)
		}
		var content any
		if raw := res.Msg.GetItem().GetContentJson(); len(raw) > 0 {
			if content, err = decodeJSON(raw); err != nil {
				h.t.Fatalf("content: %v", err)
			}
		}
		h.record(step+" content "+strconv.Itoa(i), content)
	}
}
