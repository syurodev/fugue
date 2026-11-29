package appwin

import (
	"image"
	"testing"

	"github.com/syurodev/fugue/pkg/client"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"

	"github.com/syurodev/fugue/ui/internal/glwin"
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
	scenes := []string{shotDraftChat, shotDraftModelPopover, shotDraftEffortMenu, shotDraftRefusedStart}
	modes := []struct {
		label   string
		light   bool
		uiScale float32
	}{
		{"light-ui100", true, 1.0},
		{"dark-ui100", false, 1.0},
		{"light-ui125", true, 1.25},
		{"dark-ui125", false, 1.25},
	}
	specs := make([]shotSpec, 0, len(scenes)*len(modes))
	for _, s := range scenes {
		for _, m := range modes {
			specs = append(specs, shotSpec{
				name:    s + "-" + m.label,
				scene:   s,
				light:   m.light,
				uiScale: m.uiScale,
			})
		}
	}
	return specs
}

func buildDraftShotScreens(t *testing.T, scene string) *screens {
	t.Helper()
	sc := buildShotScreens(t, "")
	sc.composer.applyProbeResult([]client.VendorProbe{
		{Vendor: client.VendorClaude, Version: "2.1.331", VersionTested: true, Login: client.AccountLoginLoggedIn, Capability: client.Capability{Effort: true}},
		{Vendor: client.VendorCodex, Version: "0.167.0", VersionTested: true, Login: client.AccountLoginLoggedOut, Capability: client.Capability{Effort: false}},
	}, nil)
	sc.workspaces.ApplyDetail(&workspace.Detail{
		ID: "w1", Name: "fsap", ConfigHash: "hash-fsap", ConfigRevision: 2,
		Roots: []workspace.Root{
			{Name: testRootAPI, Path: "/srv/repos/fsap", Access: "rw"},
			{Name: testRootWeb, Path: "/srv/repos/web", Access: "rw"},
		},
	})
	sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{
			ID: "s1", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: "w1",
			Model: "claude-sonnet-4-5", Effort: "high", RootName: testRootAPI,
			UpdatedAt: "2026-11-29T11:00:00Z",
		},
		{
			ID: "s2", Vendor: client.VendorClaude, State: stateReady, WorkspaceID: "w1",
			Model: "claude-opus-4", Effort: "medium", RootName: testRootWeb,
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
		d.starting = true
		d.pendingPrompt = d.area.Text()
		sc.applyPostResult(session.PostResult{
			Kind: session.PostStart,
			Err: capacityRefusal(t, &hostv1.ErrorDetail{
				Code: "vendor.capacity", RunningSessions: 8, SessionLimit: 8, SessionLimitScope: "machine",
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
