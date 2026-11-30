package appwin

import (
	"image"
	"testing"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/glwin"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/shottest"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

const shotFsapPath = "/srv/repos/fsap"

const (
	shotDraftChat         = "draft-chat"
	shotDraftModelPopover = "draft-model-popover"
	shotDraftPlaceMenu    = "draft-place-menu"
	shotDraftModelSearch  = "draft-model-menu-search"
	shotDraftModelStates  = "draft-model-menu-states"
	shotDraftNarrow       = "draft-narrow-overflow"
	shotDraftRefusedStart = "draft-refused-start"
	shotSessionRunning    = "session-running-stop"
	shotDraftSlash        = "draft-slash-menu"
	shotDraftAtMenu       = "draft-at-menu"
	shotDraftAttachments  = "draft-attachments"
	shotDraftTooLarge     = "draft-attachments-too-large"
	// FUG-134: the permission mode chip.
	shotDraftModeMenu  = "draft-mode-menu"
	shotSessionAuto    = "session-mode-auto"
	shotSessionPending = "session-mode-codex-pending"
)

// draftShotScenes lists every scene of the draft and in-session composer
// shots.
func draftShotScenes() []string {
	return []string{
		shotDraftChat, shotDraftModelPopover, shotDraftModelSearch, shotDraftModelStates, shotDraftPlaceMenu, shotDraftNarrow,
		shotDraftRefusedStart, shotSessionRunning, shotDraftSlash,
		shotDraftAtMenu, shotDraftAttachments, shotDraftTooLarge,
		shotDraftModeMenu, shotSessionAuto, shotSessionPending,
	}
}

func draftShotSpecs() []shotSpec {
	specs := make([]shotSpec, 0, 16)
	for _, s := range draftShotScenes() {
		specs = append(specs,
			shotSpec{name: s + "-" + shotLight100, scene: s, light: true, uiScale: 1.0},
			shotSpec{name: s + "-" + shotDark100, scene: s, light: false, uiScale: 1.0},
			shotSpec{name: s + "-" + shotLight125, scene: s, light: true, uiScale: 1.25},
			shotSpec{name: s + "-" + shotDark125, scene: s, light: false, uiScale: 1.25},
		)
	}
	return specs
}

func buildDraftShotScreens(t *testing.T, scene string) *screens {
	t.Helper()
	sc := buildShotScreens(t, "")
	sc.applyConnectionUpdate(hostconn.StateConnected, "")
	sc.composer.applyProbeResult([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true, Interrupt: true, ImageInput: true, FileInput: true}},
		{Vendor: client.VendorCodex, Version: draftTestCodexVersion, VersionTested: true, Login: client.AccountLoginLoggedOut, Capability: client.Capability{Effort: false}},
	}, nil)
	sc.workspaces.ApplyDetail(&workspace.Detail{
		ID: "w1", Name: "fsap", ConfigHash: "hash-fsap", ConfigRevision: 2,
		Roots: []workspace.Root{
			{Name: testRootAPI, Path: "/srv/repos/" + "fsap", Access: "rw"},
			{Name: testRootWeb, Path: "/srv/repos/web", Access: "rw"},
		},
	})
	sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{
			ID: "s1", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: "w1",
			Model: draftTestSonnetModel, Effort: testStartEffort, RootName: testRootAPI,
			UpdatedAt: "2026-11-29T11:00:00Z",
		},
		{
			ID: "s2", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: "w1",
			Model: draftTestOpusModel, Effort: "medium", RootName: testRootWeb,
			UpdatedAt: "2026-11-29T10:00:00Z",
		},
	}})

	return applyDraftShotScene(t, sc, scene)
}

func TestDraftComposerShots(t *testing.T) {
	t.Parallel()
	win, err := glwin.Open(shotWindowW, shotWindowH)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	rendered := map[string]*image.RGBA{}
	for _, spec := range draftShotSpecs() {
		img := renderAppShot(t, win, spec, buildDraftShotScreens(t, spec.scene))
		shottest.Compare(t, spec.name, img)
		if isUniformRGBA(img) {
			t.Fatalf("shot %s is blank/uniform", spec.name)
		}
		rendered[spec.name] = img
	}
	for _, scene := range draftShotScenes() {
		if !imagesDifferRGBA(rendered[scene+"-light-ui100"], rendered[scene+"-dark-ui100"]) {
			t.Fatalf("%s light and dark shots are identical", scene)
		}
		if !imagesDifferRGBA(rendered[scene+"-light-ui100"], rendered[scene+"-light-ui125"]) {
			t.Fatalf("%s 100%% and 125%% shots are identical", scene)
		}
	}
}
