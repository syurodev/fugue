package app

import (
	"context"
	"encoding/json"
	"sync"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/environments"
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const deployedText = "deployed by the test tool"

// FUG-134 on the production wiring: a real adapter process (the test binary
// posing as the Claude CLI) takes the mode at start and on a switch.
func TestStartInAModeAndSwitchOnTheProductionWiring(t *testing.T) {
	t.Parallel()
	f := newVendorServiceFixture(t)
	view, err := f.svc.Start(t.Context(), testAppPrincipal, &StartVendorSession{
		CommandID: "mode-start", Vendor: VendorClaude, WorkspaceID: f.ws, Profile: VendorProfile{PermissionMode: tModePlan},
	})
	if err != nil {
		t.Fatal(err)
	}
	if view.PermissionMode != tModePlan {
		t.Fatalf("mode after a start in plan = %q", view.PermissionMode)
	}
	switched, err := f.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "mode-switch", SessionID: view.ID, Mode: tModeAcceptEdits})
	if err != nil || switched.PermissionMode != tModeAcceptEdits || switched.PendingPermissionMode != "" {
		t.Fatalf("switch = %+v, %v", switched, err)
	}
	listed, _, err := f.svc.List(t.Context(), testAppPrincipal)
	if err != nil || len(listed) != 1 || listed[0].PermissionMode != tModeAcceptEdits {
		t.Fatalf("list = %+v, %v", listed, err)
	}
	_, err = f.svc.Start(t.Context(), testAppPrincipal, &StartVendorSession{
		CommandID: "mode-bad", Vendor: VendorClaude, WorkspaceID: f.ws, Profile: VendorProfile{PermissionMode: tModeBypass},
	})
	requireCode(t, err, errcode.VendorInvalidMode)
}

// A Fugue tool call still goes through Decide after the session is switched to
// the most permissive mode Fugue lists (VR-13, VR-E13): the hard rule of the
// env tag asks every time and a vendor mode changes nothing about it.
func TestFugueToolStillGoesThroughDecideAfterTheMostPermissiveMode(t *testing.T) {
	t.Parallel()
	var runs []string
	var runsMu sync.Mutex
	deploy := &FugueTool{
		Name: toolDeploy, Description: "deploy tool", Descriptor: interaction.Descriptor{Risk: interaction.RiskWrite, Confirm: interaction.ConfirmEnvTag}, Plan: deployPlan,
		Run: func(_ context.Context, _ string, args json.RawMessage) (string, error) {
			runsMu.Lock()
			defer runsMu.Unlock()
			runs = append(runs, string(args))
			return deployedText, nil
		},
	}
	f := newVendorServiceFixtureWith(t, []*FugueTool{deploy})
	tools, err := f.rt.SessionTools()
	if err != nil {
		t.Fatal(err)
	}
	session := f.start(t, "mode-decide-1")
	if _, err = f.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "mode-decide-set", SessionID: session.ID, Mode: tModeAuto}); err != nil {
		t.Fatal(err)
	}
	token, err := tools.tokens.mint(session.ID, vendorSessionRole)
	if err != nil {
		t.Fatal(err)
	}
	binding, err := tools.Attach(token.Reveal())
	if err != nil {
		t.Fatal(err)
	}
	f.assertProdAsksAndDenies(t, tools, binding)
	// A tag that needs no confirmation still runs without a prompt: the mode
	// neither adds nor removes Fugue's own rules.
	if res, callErr := tools.Call(t.Context(), binding, toolDeploy, []byte(`{"env":"`+environments.TagDev+`"}`)); callErr != nil || res.IsError {
		t.Fatalf("dev call = %+v, %v", res, callErr)
	}
	runsMu.Lock()
	defer runsMu.Unlock()
	if diff := cmp.Diff([]string{`{"env":"dev"}`}, runs); diff != "" {
		t.Fatalf("runs (-want +got):\n%s", diff)
	}
}
