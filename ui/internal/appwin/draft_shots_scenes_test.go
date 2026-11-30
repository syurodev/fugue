package appwin

import (
	"testing"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

const (
	shotLongRoot  = "payments-service-api-gateway-service-internal"
	shotLongModel = "claude-sonnet-4-5-20250929"
)

// draftShotSceneSetups maps each scene to the state it puts the composer in
// after the shared fixture is built.
func draftShotSceneSetups() map[string]func(t *testing.T, sc *screens) {
	return map[string]func(t *testing.T, sc *screens){
		shotDraftChat:         func(*testing.T, *screens) {},
		shotDraftModelPopover: func(_ *testing.T, sc *screens) { sc.composer.draft.modelPop.Open() },
		shotDraftModelSearch:  setupModelMenuSearch,
		shotDraftModelStates:  setupModelMenuStates,
		shotDraftPlaceMenu:    func(_ *testing.T, sc *screens) { sc.composer.draft.placeMenu.Open() },
		shotDraftNarrow:       setupNarrowDraft,
		shotDraftRefusedStart: setupRefusedDraft,
		shotDraftSlash:        setupSlashDraft,
		shotDraftAtMenu:       setupAtDraft,
		shotDraftAttachments:  setupAttachmentsDraft,
		shotDraftTooLarge:     setupTooLargeDraft,
		shotDraftModeMenu:     setupModeMenuDraft,
	}
}

func setupNarrowDraft(t *testing.T, sc *screens) {
	t.Helper()
	d := sc.composer.draft
	sc.workspaces.ApplyDetail(&workspace.Detail{
		ID: "w1", Name: "fsap", ConfigHash: "hash-fsap", ConfigRevision: 3,
		Roots: []workspace.Root{
			{Name: testRootAPI, Path: shotFsapPath, Access: "rw"},
			{Name: shotLongRoot, Path: "/srv/repos/payments", Access: "rw"},
		},
	})
	d.model = shotLongModel
	d.rootSel = shotLongRoot
}

func setupRefusedDraft(t *testing.T, sc *screens) {
	t.Helper()
	d := sc.composer.draft
	d.trackStart("shot-start", &pendingDraftStart{draftGen: d.gen, prompt: d.area.Text()})
	sc.applyPostResult(session.PostResult{
		Kind:      session.PostStart,
		CommandID: "shot-start",
		Err: capacityRefusal(t, &hostv1.ErrorDetail{
			Code: draftTestCapacityCode, RunningSessions: 8, SessionLimit: 8, SessionLimitScope: draftTestCapacityScope,
		}),
	})
}

// applyDraftShotScene opens the scene's draft, or the running session for the
// in-session scene, and returns the screens.
func applyDraftShotScene(t *testing.T, sc *screens, scene string) *screens {
	t.Helper()
	if scene == shotSessionAuto || scene == shotSessionPending {
		return applyModeSessionShot(t, sc, scene)
	}
	if scene == shotSessionRunning {
		sc.sidebar.Upsert(&session.Session{
			ID: "s3", Vendor: client.VendorClaude, State: stateRunning, WorkspaceID: "w1",
			Model: draftTestSonnetModel, Effort: testStartEffort, RootName: testRootAPI,
			UpdatedAt: "2026-11-29T12:00:00Z",
		})
		sc.openSession("s3")
		sc.composer.stateFor("s3").area.SetText("Also cover the web root")
		return sc
	}
	sc.openDraft("")
	sc.composer.draft.area.SetText("Summarize recent changes in the API root")
	draftShotSceneSetups()[scene](t, sc)
	return sc
}

func setupSlashDraft(_ *testing.T, sc *screens) {
	sc.applyComposerResult(session.Result{Kind: session.ResultCommands, Session: "s1", Commands: slashTestCommands(1)})
	d := sc.composer.draft
	d.area.SetText("/")
	d.slash.Open()
}

func setupAtDraft(_ *testing.T, sc *screens) {
	d := sc.composer.draft
	root := mentionRoot{workspace: "w1", root: testRootAPI}
	cache := sc.composer.mentions
	cache.ignores[root] = &mentionIgnore{loaded: true}
	cache.dirs[mentionDirKey{root, "internal/http"}] = &mentionListing{loaded: true, entries: []workspace.Entry{
		{Name: "handlers.go"}, {Name: mentionFileRouter}, {Name: "router_test.go"}, {Name: "routes", Dir: true},
	}}
	d.area.SetText("Add rate limiting to @internal/http/handlers.go and @internal/http/rout")
	d.slash.Open()
}

func setupAttachmentsDraft(_ *testing.T, sc *screens) {
	d := sc.composer.draft
	d.attach.add(uiAttachment{name: "spec-v2.pdf", mediaType: mediaPDF, data: make([]byte, 1258291)})
	d.attach.add(uiAttachment{name: "login-screen.png", mediaType: mediaPNG, data: make([]byte, 348160)})
	d.area.SetText("Compare the screenshot with the spec and list every mismatch")
}

func setupTooLargeDraft(_ *testing.T, sc *screens) {
	d := sc.composer.draft
	for _, name := range []string{"design-a.pdf", "design-b.pdf", "design-c.pdf"} {
		d.attach.add(uiAttachment{name: name, mediaType: mediaPDF, data: make([]byte, 9<<20)})
	}
	d.area.SetText("Summarize the three designs")
}

// shotModeCaps are the probed capabilities of the mode shots: the vendors list
// their own modes, so the mode chip appears.
func shotModeCaps(t *testing.T, sc *screens) {
	t.Helper()
	claude := *claudeModes()
	claude.Interrupt, claude.ImageInput, claude.FileInput = true, true, true
	sc.composer.applyProbeResult([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: claude},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: *codexModes()},
	}, nil)
}

// setupModeMenuDraft opens the draft's mode menu over Claude's own modes, with
// Plan chosen: the auto row is warned, no mode is forbidden.
func setupModeMenuDraft(t *testing.T, sc *screens) {
	t.Helper()
	shotModeCaps(t, sc)
	sc.composer.chooseDraftMode(tModePlan)
	sc.composer.draft.modeMenu.Open()
}

// applyModeSessionShot opens a running session in auto (the warning on the
// chip and in the open menu) or a Codex session whose switch is pending.
func applyModeSessionShot(t *testing.T, sc *screens, scene string) *screens {
	t.Helper()
	shotModeCaps(t, sc)
	sess := session.Session{
		ID: "s3", Vendor: client.VendorClaude, State: stateRunning, WorkspaceID: "w1",
		Model: draftTestSonnetModel, Effort: testStartEffort, RootName: testRootAPI,
		PermissionMode: tModeAuto, UpdatedAt: "2026-11-29T12:00:00Z",
	}
	if scene == shotSessionPending {
		sess = session.Session{
			ID: "s3", Vendor: client.VendorCodex, State: stateReady, WorkspaceID: "w1",
			Model: "gpt-5.2", RootName: testRootAPI, PermissionMode: tCodexWrite, UpdatedAt: "2026-11-29T12:00:00Z",
		}
		sc.composer.modePending["s3"] = pendingMode{mode: tCodexRead, cmdID: "shot-mode"}
	}
	sc.sidebar.Upsert(&sess)
	sc.openSession("s3")
	sc.composer.stateFor("s3").area.SetText("Also cover the web root")
	if scene == shotSessionAuto {
		sc.composer.sessionChipsFor("s3").modeMenu.Open()
	}
	return sc
}
