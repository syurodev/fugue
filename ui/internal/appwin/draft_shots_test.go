package appwin

import (
	"image"
	"testing"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/glwin"
	"github.com/syurodev/fugue/ui/internal/hostconn"
	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/shottest"
	"github.com/syurodev/fugue/ui/internal/workspace"
)

const (
	shotDraftChat         = "draft-chat"
	shotDraftModelPopover = "draft-model-popover"
	shotDraftEffortMenu   = "draft-effort-menu"
	shotDraftRefusedStart = "draft-refused-start"
)

func draftShotSpecs() []shotSpec {
	specs := make([]shotSpec, 0, 16)
	for _, s := range []string{shotDraftChat, shotDraftModelPopover, shotDraftEffortMenu, shotDraftRefusedStart} {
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
		{Vendor: client.VendorClaude, Version: draftTestClaudeVersion, VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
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

	sc.openDraft("")
	d := sc.composer.draft
	d.area.SetText("Summarize recent changes in the API root")

	switch scene {
	case shotDraftChat:
	case shotDraftModelPopover:
		d.modelPop.Open()
	case shotDraftEffortMenu:
		d.effortMenu.Open()
	case shotDraftRefusedStart:
		d.trackStart("shot-start", &pendingDraftStart{draftGen: d.gen, prompt: d.area.Text()})
		sc.applyPostResult(session.PostResult{
			Kind:      session.PostStart,
			CommandID: "shot-start",
			Err: capacityRefusal(t, &hostv1.ErrorDetail{
				Code: draftTestCapacityCode, RunningSessions: 8, SessionLimit: 8, SessionLimitScope: draftTestCapacityScope,
			}),
		})
	}
	return sc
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
	for _, scene := range []string{shotDraftChat, shotDraftModelPopover, shotDraftEffortMenu, shotDraftRefusedStart} {
		if !imagesDifferRGBA(rendered[scene+"-light-ui100"], rendered[scene+"-dark-ui100"]) {
			t.Fatalf("%s light and dark shots are identical", scene)
		}
		if !imagesDifferRGBA(rendered[scene+"-light-ui100"], rendered[scene+"-light-ui125"]) {
			t.Fatalf("%s 100%% and 125%% shots are identical", scene)
		}
	}
}
