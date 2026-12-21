package hostapi

// ComposerService over a real host whose vendor adapters run this test binary
// as the vendor CLI (FUG-396): each read returns the host's rules, and the
// session-bound reads follow the session through close.

import (
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

const (
	composerFuguePrefix = "fugue:"
	composerGroupFugue  = "fugue"
	composerTextPlain   = "text/plain"
)

func getDraft(t *testing.T, v *vendorHost, req *vendorsv1.GetDraftComposerRequest) *vendorsv1.GetDraftComposerResponse {
	t.Helper()
	res, err := v.composer.GetDraftComposer(t.Context(), connect.NewRequest(req))
	if err != nil {
		t.Fatal(err)
	}
	return res.Msg
}

func TestComposerDraftDefaultsWithNoSession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	msg := getDraft(t, v, &vendorsv1.GetDraftComposerRequest{WorkspaceId: wsID})
	if d := msg.Defaults; d.Vendor != vendorsv1.Vendor_VENDOR_CLAUDE || d.Model != "" || d.RootName != workspaceTestMainRoot {
		t.Fatalf("defaults with no session = %+v", d)
	}
	if len(msg.Groups) != 3 || msg.SendBlocked || msg.SendHint != "" {
		t.Fatalf("answer = %+v", msg)
	}
}

func TestComposerDraftDefaultsFollowTheLatestSession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	v.start(t, "composer-defaults", wsID)
	msg := getDraft(t, v, &vendorsv1.GetDraftComposerRequest{WorkspaceId: wsID})
	if d := msg.Defaults; d.Vendor != vendorsv1.Vendor_VENDOR_CLAUDE || d.Model != modeFakeModel || d.Effort != modeFakeEffort || d.RootName != workspaceTestMainRoot {
		t.Fatalf("defaults = %+v, want the started session's profile", d)
	}
	if msg.ChipModel != modeFakeModel || len(msg.RecentModels) != 1 || msg.RecentModels[0] != modeFakeModel {
		t.Fatalf("chip %q, recent %v", msg.ChipModel, msg.RecentModels)
	}
	if len(msg.UsableRootNames) != 1 || msg.UsableRootNames[0] != workspaceTestMainRoot {
		t.Fatalf("usable roots = %v", msg.UsableRootNames)
	}
}

// codexGroup returns the codex group and fails on rows in any other group.
func codexGroup(t *testing.T, msg *vendorsv1.GetDraftComposerResponse) *vendorsv1.ModelMenuGroup {
	t.Helper()
	var codex *vendorsv1.ModelMenuGroup
	for _, g := range msg.Groups {
		if g.Vendor == vendorsv1.Vendor_VENDOR_CODEX {
			codex = g
		} else if len(g.Rows) != 0 {
			t.Errorf("group %v has rows for a codex search: %+v", g.Vendor, g.Rows)
		}
	}
	return codex
}

func TestComposerDraftMenuFiltersAcrossVendorsAndGuardsTheRoot(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	req := &vendorsv1.GetDraftComposerRequest{
		WorkspaceId: wsID, Query: "GPT-LISTED",
		Choice: &vendorsv1.DraftChoice{Vendor: vendorsv1.Vendor_VENDOR_CODEX, Model: "gpt-listed", RootName: "gone"},
	}
	var msg *vendorsv1.GetDraftComposerResponse
	var codex *vendorsv1.ModelMenuGroup
	// A first listing that outlasts the call answers "loading"; asking again
	// picks up the cached result.
	for range 20 {
		msg = getDraft(t, v, req)
		codex = codexGroup(t, msg)
		if codex != nil && !codex.Loading {
			break
		}
	}
	if codex == nil || len(codex.Rows) != 1 || codex.Rows[0].Id != "gpt-listed" || !codex.Rows[0].Checked {
		t.Fatalf("codex group = %+v", codex)
	}
	if !msg.SendBlocked || !strings.Contains(msg.SendHint, "Pick one of its folders") {
		t.Fatalf("a root outside the workspace must block: %+v", msg)
	}
}

// draftWorkspaceName is the name workspaceWithRoot gives its workspace.
const draftWorkspaceName = "vendor-ws"

func TestComposerDraftNamesItsWorkspaceAndFolder(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	req := &vendorsv1.GetDraftComposerRequest{WorkspaceId: wsID, Choice: &vendorsv1.DraftChoice{Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, RootName: workspaceTestMainRoot}}
	req.Choice.RootName = "gone"
	if blocked := getDraft(t, v, req); blocked.WorkspaceId != wsID || blocked.WorkspaceName != draftWorkspaceName || blocked.FolderName != "" {
		t.Fatalf("a blocked draft names its workspace and no folder: %+v", blocked)
	}
	req.Choice.RootName = workspaceTestMainRoot
	if ok := getDraft(t, v, req); ok.SendBlocked || ok.FolderName != workspaceTestMainRoot || ok.WorkspaceName != draftWorkspaceName || ok.WorkspaceId != wsID {
		t.Fatalf("a usable root is the draft's folder: %+v", ok)
	}
}

func TestComposerDraftRejectsAnUnknownWorkspaceAndALongQuery(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	if _, err := v.composer.GetDraftComposer(t.Context(), connect.NewRequest(&vendorsv1.GetDraftComposerRequest{WorkspaceId: "missing-workspace"})); err == nil {
		t.Fatal("an unknown workspace must be refused")
	}
	long := strings.Repeat("x", composerMaxStringBytes+1)
	if _, err := v.composer.GetDraftComposer(t.Context(), connect.NewRequest(&vendorsv1.GetDraftComposerRequest{Query: long})); connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("long query error = %v, want invalid_argument", err)
	}
}

func getMenu(t *testing.T, v *vendorHost, req *vendorsv1.GetCommandMenuRequest) *vendorsv1.GetCommandMenuResponse {
	t.Helper()
	res, err := v.composer.GetCommandMenu(t.Context(), connect.NewRequest(req))
	if err != nil {
		t.Fatal(err)
	}
	return res.Msg
}

func TestComposerCommandMenuForASession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	session := v.start(t, "composer-menu", v.workspaceWithRoot(t, t.TempDir()))
	awaitCommandRevision(t, stream, session.SessionId, 0)
	menu := getMenu(t, v, &vendorsv1.GetCommandMenuRequest{SessionId: session.SessionId})
	if !menu.Show || len(menu.Groups) != 2 || menu.Groups[0].Id != "vendor" || menu.Groups[1].Id != composerGroupFugue {
		t.Fatalf("session menu = %+v", menu)
	}
	if first := menu.Groups[0].Rows[0]; first.Name != "clear" || first.Description != "Start over with empty context" {
		t.Fatalf("first vendor row = %+v", first)
	}
	if team := menu.Groups[1].Rows[0]; team.Name != composerFuguePrefix+"team" || !team.Disabled || team.Reason != "Not available yet" {
		t.Fatalf("fugue row = %+v", team)
	}
}

func TestComposerCommandMenuForADraftRemembersTheLastList(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	stream := subscribeVendorSessions(t, v.host, nil)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	draft := &vendorsv1.GetCommandMenuRequest{Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, WorkspaceId: wsID, RootName: workspaceTestMainRoot}

	before := getMenu(t, v, draft)
	if !before.Show || before.Note != app.CommandNoteNoList || len(before.Groups) != 0 {
		t.Fatalf("draft menu before any session = %+v", before)
	}

	session := v.start(t, "composer-draft-menu", wsID)
	awaitCommandRevision(t, stream, session.SessionId, 0)
	getMenu(t, v, &vendorsv1.GetCommandMenuRequest{SessionId: session.SessionId})
	draft.Query = composerFuguePrefix
	after := getMenu(t, v, draft)
	if after.Note != app.CommandNoteFromLast || len(after.Groups) != 1 {
		t.Fatalf("draft menu after a session = %+v", after)
	}
	for _, r := range after.Groups[0].Rows {
		if !r.Disabled || r.Reason != "Needs a running session" {
			t.Errorf("draft fugue row = %+v", r)
		}
	}
}

func TestComposerStateOfARunningSession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	sessionID := v.readySession(t, "composer-state", "", t.TempDir())
	live, err := v.composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{SessionId: sessionID}))
	if err != nil {
		t.Fatal(err)
	}
	policy := live.Msg.ContextRefresh
	if live.Msg.Stopped || live.Msg.Banner != nil || len(policy.RefreshOn) != 3 || len(policy.TurnStates) != 2 || len(live.Msg.MultiAgentCommands) != 0 {
		t.Fatalf("live state = %+v", live.Msg)
	}
	if _, err = v.composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{})); connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("a request with no session: %v, want invalid_argument", err)
	}
}

func TestComposerStateNamesEnterAndCarriesTheSessionFacts(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	sessionID := v.readySession(t, "composer-enter", "", t.TempDir())
	live, err := v.composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{SessionId: sessionID}))
	if err != nil {
		t.Fatal(err)
	}
	m := live.Msg
	if m.EnterAction != vendorsv1.ComposerAction_COMPOSER_ACTION_SEND || m.BlockedReason != "" || m.QueueMax != 10 || len(m.Queue) != 0 {
		t.Fatalf("a ready session sends: %+v", m)
	}
	if s := m.Session; s.GetState() != string(app.SessionStatusReady) || s.GetVendor() != vendorsv1.Vendor_VENDOR_CLAUDE {
		t.Fatalf("session facts = %+v", s)
	}
	// The root name and effort ride with the facts; a live session is not closable.
	if s := m.Session; s.GetRootName() != workspaceTestMainRoot || s.GetEffort() != cardHigh || s.GetClosable() {
		t.Fatalf("session root, resume and close facts = %+v", s)
	}
}

func TestComposerStateOfAClosedSession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	sessionID := v.readySession(t, "composer-closed", "", t.TempDir())
	stream := subscribeVendorSessions(t, v.host, nil)
	defer closeQuietly(stream)
	if _, err := v.vendors.CloseSession(t.Context(), connect.NewRequest(&vendorsv1.CloseSessionRequest{CommandId: "composer-close", SessionId: sessionID})); err != nil {
		t.Fatal(err)
	}
	awaitVendorState(t, stream, sessionID, "closed")
	code := int32(1)
	closed, err := v.composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{SessionId: sessionID, VendorExitCode: &code}))
	if err != nil {
		t.Fatal(err)
	}
	if !closed.Msg.Stopped || closed.Msg.Banner.GetTitle() != "Session closed" || closed.Msg.Banner.GetQuietHint() != app.StoppedQuietHint {
		t.Fatalf("closed state = %+v", closed.Msg)
	}
	if s := closed.Msg.Session; s.GetClosable() || s.GetResumable() != closed.Msg.SendResumes {
		t.Fatalf("a closed session is not closable and its resumable flag is the host's: %+v", s)
	}
	if blocked := closed.Msg.EnterAction == vendorsv1.ComposerAction_COMPOSER_ACTION_BLOCKED; blocked == closed.Msg.SendResumes || blocked != (closed.Msg.BlockedReason == closed.Msg.Banner.GetLockedText() && closed.Msg.BlockedReason != "") {
		t.Fatalf("a stopped session blocks with the locked line exactly when Send cannot resume it: %+v", closed.Msg)
	}
}

func TestComposerCheckAttachments(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	res, err := v.composer.CheckAttachments(t.Context(), connect.NewRequest(&vendorsv1.CheckAttachmentsRequest{
		Vendor: vendorsv1.Vendor_VENDOR_CLAUDE,
		Files: []*vendorsv1.AttachmentCandidate{
			{Name: "../notes\u202e.md", Size: 10},
			{Name: "empty.txt", MediaType: composerTextPlain, Size: 0},
			{Name: "tool.exe", MediaType: "application/octet-stream", Size: 4},
		},
	}))
	if err != nil {
		t.Fatal(err)
	}
	got := res.Msg.Verdicts
	if len(got) != 3 || got[0].Name != "notes.md" || got[0].MediaType != composerTextPlain || got[0].Kind != vendorsv1.AttachmentKind_ATTACHMENT_KIND_TEXT || got[0].Error != "" {
		t.Fatalf("verdicts = %+v", got)
	}
	if !strings.Contains(got[1].Error, "empty") || !strings.Contains(got[2].Error, "unsupported") {
		t.Fatalf("refusals = %q, %q", got[1].Error, got[2].Error)
	}
	if res.Msg.MaxAttachments != app.AttachmentMaxCount || res.Msg.MaxFileBytes != app.AttachmentMaxFileBytes {
		t.Fatalf("limits = %+v", res.Msg)
	}
	_, err = v.composer.CheckAttachments(t.Context(), connect.NewRequest(&vendorsv1.CheckAttachmentsRequest{Files: make([]*vendorsv1.AttachmentCandidate, composerMaxFiles+1)}))
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("too many files: %v, want invalid_argument", err)
	}
}

func TestComposerUnspecifiedVendorMeansClaudeEverywhere(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	res, err := v.composer.CheckAttachments(t.Context(), connect.NewRequest(&vendorsv1.CheckAttachmentsRequest{
		Files: []*vendorsv1.AttachmentCandidate{{Name: "a.md", Size: 4}},
	}))
	if err != nil || len(res.Msg.Verdicts) != 1 || res.Msg.Verdicts[0].Error != "" {
		t.Fatalf("an unspecified vendor must read as Claude: %v, %+v", err, res)
	}
	msg := getDraft(t, v, &vendorsv1.GetDraftComposerRequest{Choice: &vendorsv1.DraftChoice{Model: "m"}})
	if msg.Choice.Vendor != vendorsv1.Vendor_VENDOR_CLAUDE || msg.SendBlocked {
		t.Fatalf("a draft with no vendor and no workspace = %+v", msg)
	}
	if msg.PermissionChip.GetLabel() != "Vendor default" {
		t.Fatalf("permission chip = %+v", msg.PermissionChip)
	}
}

func TestComposerRefusesOverlongStrings(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, false)
	long := strings.Repeat("x", composerMaxStringBytes+1)
	_, err := v.composer.GetDraftComposer(t.Context(), connect.NewRequest(&vendorsv1.GetDraftComposerRequest{Choice: &vendorsv1.DraftChoice{Model: long}}))
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Errorf("long choice model: %v", err)
	}
	_, err = v.composer.GetCommandMenu(t.Context(), connect.NewRequest(&vendorsv1.GetCommandMenuRequest{SessionId: long}))
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Errorf("long session id (menu): %v", err)
	}
	_, err = v.composer.GetComposerState(t.Context(), connect.NewRequest(&vendorsv1.GetComposerStateRequest{SessionId: long}))
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Errorf("long session id (state): %v", err)
	}
	_, err = v.composer.CheckAttachments(t.Context(), connect.NewRequest(&vendorsv1.CheckAttachmentsRequest{
		Files: []*vendorsv1.AttachmentCandidate{{Name: strings.Repeat("n", composerMaxFileField+1), Size: 1}},
	}))
	if connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Errorf("long file name: %v", err)
	}
}

func TestComposerDraftCarriesThePermissionChip(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	msg := getDraft(t, v, &vendorsv1.GetDraftComposerRequest{
		WorkspaceId: wsID,
		Choice:      &vendorsv1.DraftChoice{Vendor: vendorsv1.Vendor_VENDOR_CLAUDE, PermissionMode: modePlan},
	})
	if len(msg.PermissionOptions) == 0 {
		t.Fatal("the draft lists no permission options")
	}
	var plan bool
	for _, o := range msg.PermissionOptions {
		if o.Id == modeBypass {
			t.Fatal("bypassPermissions must never be listed")
		}
		plan = plan || o.Id == modePlan
	}
	if !plan || msg.PermissionChip == nil || msg.PermissionChip.Label == "" || msg.PermissionChip.ReadOnly {
		t.Fatalf("options %v, chip %+v", msg.PermissionOptions, msg.PermissionChip)
	}
}

func TestPromptQueueRPCsAnswerForASession(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	sessionID := v.readySession(t, "queue-rpc", "", t.TempDir())
	res, err := v.vendors.CancelQueuedPrompts(t.Context(), connect.NewRequest(&vendorsv1.CancelQueuedPromptsRequest{CommandId: "cancel-all", SessionId: sessionID}))
	if err != nil || res.Msg.Cancelled != 0 || res.Msg.Message == "" {
		t.Fatalf("cancelling an empty queue = %v, %v", res, err)
	}
	if _, err = v.vendors.CancelQueuedPrompts(t.Context(), connect.NewRequest(&vendorsv1.CancelQueuedPromptsRequest{CommandId: "cancel-x", SessionId: "no-such-session"})); err == nil {
		t.Fatal("an unknown session must be refused")
	}
	// Claude can steer, so the host holds no queue for it.
	_, err = v.vendors.QueuePrompt(t.Context(), connect.NewRequest(&vendorsv1.QueuePromptRequest{CommandId: "q1", SessionId: sessionID, Text: "hi"}))
	if connect.CodeOf(err) == connect.CodeUnknown || err == nil {
		t.Fatalf("a queue for a vendor that can steer must be refused with a typed code: %v", err)
	}
}
