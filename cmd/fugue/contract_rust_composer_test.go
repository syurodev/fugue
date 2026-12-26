package main

import (
	"slices"
	"strings"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// The composer's reads and the session tree (FUG-621 part 3): the same calls on
// both hosts against the scripted vendor of the runtime cases.

const (
	rustComposerText = "text/plain"
	unknownWorkspace = "0190d6b2-0000-7000-8000-000000000999"

	// What the cases choose, and a root that is not there.
	composerMode    = "plan"
	composerEffort  = "high"
	composerModel   = "default"
	composerMissing = "nope"
)

func composerCases() []contractCase {
	return []contractCase{
		{name: "composer and tree refusals", seed: seedVendor, run: runComposerRefusals},
		{name: "composer and tree", seed: seedFlag(flagControls), run: runComposer, stored: goView},
	}
}

func composerOf(conn *contractConn) vendorsv1connect.ComposerServiceClient {
	return vendorsv1connect.NewComposerServiceClient(conn.hc, probeBaseURL)
}

func treeOf(workspaceID string) *vendorsv1.ListSessionTreeRequest {
	return &vendorsv1.ListSessionTreeRequest{WorkspaceId: workspaceID}
}

func runComposerRefusals(h *contractHost) {
	unhelloed := h.connect()
	contractCall(h, "draft before hello", composerOf(unhelloed).GetDraftComposer, &vendorsv1.GetDraftComposerRequest{})
	contractCall(h, "menu before hello", composerOf(unhelloed).GetCommandMenu, &vendorsv1.GetCommandMenuRequest{})
	contractCall(h, "state before hello", composerOf(unhelloed).GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: unknownSession})
	contractCall(h, "check before hello", composerOf(unhelloed).CheckAttachments, &vendorsv1.CheckAttachmentsRequest{})
	contractCall(h, "tree before hello", vendorsOf(unhelloed).ListSessionTree, treeOf(contractWorkspace))

	conn, client := h.vendorClient()
	composer := composerOf(conn)
	contractCall(h, "tree while locked", client.ListSessionTree, treeOf(contractWorkspace))
	contractCall(h, "state while locked", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: unknownSession})
	h.unlock(conn)

	long := strings.Repeat("x", 257)
	for _, refused := range []struct {
		step    string
		request *vendorsv1.GetDraftComposerRequest
	}{
		{"draft of a long workspace", &vendorsv1.GetDraftComposerRequest{WorkspaceId: long}},
		{"draft of a long query", &vendorsv1.GetDraftComposerRequest{Query: long}},
		{"draft of a long model", &vendorsv1.GetDraftComposerRequest{Choice: &vendorsv1.DraftChoice{Model: long}}},
		{"draft of a long root", &vendorsv1.GetDraftComposerRequest{Choice: &vendorsv1.DraftChoice{RootName: long}}},
		{"draft of no workspace", &vendorsv1.GetDraftComposerRequest{WorkspaceId: unknownWorkspace}},
	} {
		contractCall(h, refused.step, composer.GetDraftComposer, refused.request)
	}
	contractCall(h, "menu of a long query", composer.GetCommandMenu, &vendorsv1.GetCommandMenuRequest{Query: long})
	contractCall(h, "menu of nobody", composer.GetCommandMenu, &vendorsv1.GetCommandMenuRequest{SessionId: unknownSession})
	contractCall(h, "state of no session", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{})
	contractCall(h, "state of a long id", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: long})
	contractCall(h, "state of nobody", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: unknownSession})
	files := slices.Repeat([]*vendorsv1.AttachmentCandidate{{Name: "a.txt", MediaType: rustComposerText, Size: 1}}, 65)
	contractCall(h, "too many files", composer.CheckAttachments, &vendorsv1.CheckAttachmentsRequest{Files: files})
	contractCall(h, "a long file name", composer.CheckAttachments, &vendorsv1.CheckAttachmentsRequest{
		Files: []*vendorsv1.AttachmentCandidate{{Name: strings.Repeat("n", 513), MediaType: rustComposerText}},
	})
	contractCall(h, "tree of no workspace", client.ListSessionTree, treeOf(""))
	contractCall(h, "tree of too many ids", client.ListSessionTree, &vendorsv1.ListSessionTreeRequest{PinnedSessionIds: make([]string, 257)})
	contractCall(h, "tree of a long query", client.ListSessionTree, &vendorsv1.ListSessionTreeRequest{Query: long})
	h.served(contractCall(h, "tree of an unknown workspace", client.ListSessionTree, treeOf(unknownWorkspace)) == nil)
	// Every local client reads, as the sessions themselves.
	cli := h.join(hostv1.ClientKind_CLIENT_KIND_CLI)
	h.served(contractCall(h, "tree for the CLI", vendorsOf(cli).ListSessionTree, treeOf(contractWorkspace)) == nil)
	h.served(contractCall(h, "menu for the CLI", composerOf(cli).GetCommandMenu, &vendorsv1.GetCommandMenuRequest{}) == nil)
}

// claudeGroupOnly drops the groups of the vendors fugue-hostd has no adapter
// for. It reads them as not installed, as a Go host without their adapters does;
// the Go host here has them, and says what its own check of a missing CLI found.
func claudeGroupOnly(draft *vendorsv1.GetDraftComposerResponse) {
	draft.Groups = slices.DeleteFunc(draft.Groups, func(group *vendorsv1.ModelMenuGroup) bool {
		return group.GetVendor() != vendorsv1.Vendor_VENDOR_CLAUDE
	})
}

// composerReads is every read a pane makes of the session id, in step order.
func (h *contractHost) composerReads(conn *contractConn, step, id string) {
	h.t.Helper()
	composer := composerOf(conn)
	h.served(contractCall(h, step+" state", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: id}) == nil)
	h.served(contractCall(h, step+" tree", vendorsOf(conn).ListSessionTree, treeOf(contractWorkspace)) == nil)
}

// composerDraft records a draft the host must answer, once its models are
// listed. How soon that is depends on the load of the machine; a client asks
// again while a group loads, as here.
func (h *contractHost) composerDraft(conn *contractConn, step string, request *vendorsv1.GetDraftComposerRequest) {
	h.t.Helper()
	var draft *vendorsv1.GetDraftComposerResponse
	testutil.Poll(h.t, "the models to be listed", func() bool {
		h.bounded()
		res, err := composerOf(conn).GetDraftComposer(h.context(), connect.NewRequest(request))
		if err != nil {
			h.t.Fatalf("the %s host refused %q: %v", h.kind, step, err)
		}
		draft = res.Msg
		claudeGroupOnly(draft)
		return !slices.ContainsFunc(draft.GetGroups(), (*vendorsv1.ModelMenuGroup).GetLoading)
	})
	h.record(step, answer(h.t, draft))
}

func (h *contractHost) composerMenu(conn *contractConn, step string, request *vendorsv1.GetCommandMenuRequest) {
	h.t.Helper()
	h.served(contractCall(h, step, composerOf(conn).GetCommandMenu, request) == nil)
}

// composerBefore records what the composer and the tree say with no session yet.
func (h *contractHost) composerBefore(conn *contractConn, client vendorServiceClient) {
	h.t.Helper()
	h.composerDraft(conn, "first draft", &vendorsv1.GetDraftComposerRequest{WorkspaceId: contractWorkspace})
	h.expectPrivateListingDir()
	h.composerDraft(conn, "draft of no workspace named", &vendorsv1.GetDraftComposerRequest{})
	h.composerDraft(conn, "draft of a choice", &vendorsv1.GetDraftComposerRequest{WorkspaceId: contractWorkspace, Choice: &vendorsv1.DraftChoice{
		Model: composerModel, Effort: composerEffort, PermissionMode: composerMode, RootName: rootRepo,
	}})
	h.composerDraft(conn, "draft of a root that is not there", &vendorsv1.GetDraftComposerRequest{WorkspaceId: contractWorkspace, Query: "def", Choice: &vendorsv1.DraftChoice{
		Model: "gone", Effort: "none", PermissionMode: otherID, RootName: composerMissing,
	}})
	h.composerMenu(conn, "draft menu with no list", &vendorsv1.GetCommandMenuRequest{WorkspaceId: contractWorkspace, RootName: rootRepo})
	h.served(contractCall(h, "check files", composerOf(conn).CheckAttachments, &vendorsv1.CheckAttachmentsRequest{
		Vendor: vendorsv1.Vendor_VENDOR_CLAUDE,
		Files: []*vendorsv1.AttachmentCandidate{
			{Name: "../up/shot.png", MediaType: "IMAGE/PNG", Size: 10},
			{Name: "paper.pdf", MediaType: "application/pdf", Size: 10},
			{Name: "notes.md", MediaType: "", Size: 10},
			{Name: "tool.bin", MediaType: "application/octet-stream", Size: 10},
			{Name: "huge.txt", MediaType: rustComposerText, Size: 1 << 40},
		},
	}) == nil)
	h.served(contractCall(h, "empty tree", client.ListSessionTree, treeOf(contractWorkspace)) == nil)
}

func runComposer(h *contractHost) {
	conn, client := h.vendorClient()
	h.unlock(conn)
	h.composerBefore(conn, client)
	menu := func(step string, request *vendorsv1.GetCommandMenuRequest) {
		h.composerMenu(conn, step, request)
	}

	started := contractCall(h, "start", client.StartSession, startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace))
	id := started.GetSession().GetSessionId()
	if id == "" {
		h.t.Fatalf("the %s host started nothing: %v", h.kind, h.seen[len(h.seen)-1].Value)
	}
	h.releaseInit(client)
	h.composerReads(conn, "ready", id)
	menu("menu", &vendorsv1.GetCommandMenuRequest{SessionId: id})
	menu("menu of a word", &vendorsv1.GetCommandMenuRequest{SessionId: id, Query: "CL", MidPrompt: true})
	menu("menu of no word", &vendorsv1.GetCommandMenuRequest{SessionId: id, Query: "zz"})
	menu("draft menu from the last session", &vendorsv1.GetCommandMenuRequest{WorkspaceId: contractWorkspace, RootName: rootRepo})
	menu("draft menu of another root", &vendorsv1.GetCommandMenuRequest{WorkspaceId: contractWorkspace, RootName: composerMissing})

	h.served(contractCall(h, "send and hold", client.Send, &vendorsv1.SendRequest{CommandId: "held-1", SessionId: id, Text: contractHold}) == nil)
	h.composerReads(conn, "running", id)
	h.served(contractCall(h, "interrupt", client.Interrupt, &vendorsv1.InterruptRequest{CommandId: contractStop, SessionId: id}) == nil)
	h.awaitState(client, "ready")
	h.served(contractCall(h, "mode", client.SetSessionMode, &vendorsv1.SetSessionModeRequest{CommandId: "mode-1", SessionId: id, Mode: composerMode}) == nil)
	h.composerReads(conn, "after the mode", id)
	h.served(contractCall(h, "effort", client.SetSessionEffort, &vendorsv1.SetSessionEffortRequest{CommandId: "effort-1", SessionId: id, Effort: composerEffort}) == nil)
	h.composerReads(conn, "after the effort", id)
	h.served(contractCall(h, "model", client.SetSessionModel, &vendorsv1.SetSessionModelRequest{CommandId: "model-1", SessionId: id, Model: composerModel}) == nil)
	h.composerReads(conn, "after the model", id)
	h.composerDraft(conn, "draft after a session", &vendorsv1.GetDraftComposerRequest{WorkspaceId: contractWorkspace})

	h.composerClosed(conn, client, id)
}

// composerClosed closes the session id and records what the composer and the
// tree say of it then.
func (h *contractHost) composerClosed(conn *contractConn, client vendorServiceClient, id string) {
	h.t.Helper()
	composer := composerOf(conn)
	h.served(contractCall(h, "close", client.CloseSession, &vendorsv1.CloseSessionRequest{CommandId: "composer-close", SessionId: id}) == nil)
	h.awaitState(client, "closed")
	h.composerReads(conn, "closed", id)
	exit := int32(3)
	contractCall(h, "state with an exit code", composer.GetComposerState, &vendorsv1.GetComposerStateRequest{SessionId: id, VendorExitCode: &exit})
	contractCall(h, "menu when closed", composer.GetCommandMenu, &vendorsv1.GetCommandMenuRequest{SessionId: id})
	for _, fold := range []struct {
		step    string
		request *vendorsv1.ListSessionTreeRequest
	}{
		{"the fold", &vendorsv1.ListSessionTreeRequest{WorkspaceId: contractWorkspace, ClosedExpanded: true}},
		{"pinned", &vendorsv1.ListSessionTreeRequest{WorkspaceId: contractWorkspace, PinnedSessionIds: []string{id}}},
		{"filtered", &vendorsv1.ListSessionTreeRequest{WorkspaceId: contractWorkspace, Query: "CLOSED", Filtering: true}},
		{"no matches", &vendorsv1.ListSessionTreeRequest{WorkspaceId: contractWorkspace, Query: "nothing", Filtering: true}},
	} {
		h.served(contractCall(h, fold.step, client.ListSessionTree, fold.request) == nil)
	}
}
