package app

import (
	"context"
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspacememory"
)

const toolGatedStartup = "fugue_test_gated_startup"

// handshakeObservation is what one simulated bridge handshake saw.
type handshakeObservation struct {
	binding      SessionBinding
	listed       []string
	approveRes   FugueToolResult
	approveErr   error
	instructions string
	instrErr     error
}

// playBridgeHandshake runs svc.spawn for a session that has no row in the
// store, with a start function that does exactly what the vendor's
// `fugue mcp-bridge` does during the startup handshake (FUG-194): attach
// with the pending token, list the tools, call the approve relay and read
// the initialize instructions — all before commandCreate commits the row.
func playBridgeHandshake(t *testing.T, f *vendorServiceFixture, tools *SessionToolService, vendorName string) *handshakeObservation {
	t.Helper()
	sessionID := "bridge-handshake-" + vendorName
	spec := &vendor.StartSpec{SessionID: sessionID}
	info := &vendorstore.Session{
		ID: sessionID, Vendor: vendorName, AccountID: vendorDefaultAccount,
		Role: vendorSessionRole, WorkspaceID: f.ws, WorkspaceRoot: testRootName,
	}
	obs := &handshakeObservation{}
	err := f.svc.spawn(spec, info, func() error {
		binding, attachErr := tools.Attach(spec.SessionToken.Reveal())
		if attachErr != nil {
			return attachErr
		}
		obs.binding = binding
		views, listErr := tools.List(t.Context(), binding)
		if listErr != nil {
			return listErr
		}
		for _, view := range views {
			obs.listed = append(obs.listed, view.Name)
		}
		obs.approveRes, obs.approveErr = tools.Call(t.Context(), binding, decisionApprove,
			[]byte(`{"tool_name":"Bash","tool_use_id":"tu-handshake","input":{"command":"echo hi"}}`))
		obs.instructions, obs.instrErr = tools.Instructions(t.Context(), binding)
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return obs
}

// The MCP bridge of a starting vendor session serves its first tools/list,
// tool call and initialize while startSession still waits for the
// handshake — before commandCreate commits the vendor_sessions row. The
// binding must carry the vendor and workspace it was minted with: the store
// lookup that decided this before FUG-194 finds no row. No bridge sees an
// approve tool: vendor approvals relay through their own protocol surfaces
// (FUG-188, VR-05).
func TestStartupHandshakeServesTheMintedIdentityBeforeTheRowCommits(t *testing.T) {
	t.Parallel()
	f := newVendorServiceFixture(t)
	tools, err := f.rt.SessionTools()
	if err != nil {
		t.Fatal(err)
	}
	for _, vendorName := range []string{VendorClaude, VendorCodex, VendorAGY} {
		t.Run(vendorName, func(t *testing.T) {
			t.Parallel()
			obs := playBridgeHandshake(t, f, tools, vendorName)
			assertHandshakeBinding(t, tools, obs, vendorName, f.ws)
		})
	}
}

// assertHandshakeBinding checks that the attached binding carries the
// identity it was minted with, survived the spawn's commit, and saw neither
// an approve tool nor a serving approve call.
func assertHandshakeBinding(t *testing.T, tools *SessionToolService, obs *handshakeObservation, vendorName, workspaceID string) {
	t.Helper()
	if obs.binding.Vendor() != vendorName || obs.binding.WorkspaceID() != workspaceID {
		t.Fatalf("binding = %+v, want the minted vendor and workspace", obs.binding)
	}
	if !tools.tokens.live(obs.binding) {
		t.Fatal("the pending token did not survive the spawn's commit")
	}
	if slices.Contains(obs.listed, "approve") {
		t.Errorf("approve listed = true, want never (listed: %v)", obs.listed)
	}
	if errcode.CodeOf(obs.approveErr) != errcode.NotFound {
		t.Fatalf("approve call of a %s session = %v, want not_found", vendorName, obs.approveErr)
	}
	if obs.instrErr != nil || !strings.HasPrefix(obs.instructions, memoryInstructionsPreamble) {
		t.Fatalf("instructions during the handshake = (%q, %v), want the preamble", obs.instructions, obs.instrErr)
	}
}

// A tool whose Available gate reads only the workspace answers during the
// startup handshake from the identity the binding was minted with
// (FUG-194); a binding minted without an identity fails closed while the
// row is still missing.
func TestStartupHandshakeServesWorkspaceGatesFromTheMintedIdentity(t *testing.T) {
	t.Parallel()
	gated := &FugueTool{
		Name: toolGatedStartup, Description: "gated on the workspace",
		Available:  func(_ context.Context, info vendorstore.Session) bool { return info.WorkspaceID != "" },
		Descriptor: interaction.Descriptor{Risk: interaction.RiskRead, Confirm: interaction.ConfirmNever},
		Plan:       noFacts,
		Run:        func(context.Context, string, json.RawMessage) (string, error) { return "ok", nil },
	}
	f := newVendorServiceFixtureWith(t, []*FugueTool{gated})
	tools, err := f.rt.SessionTools()
	if err != nil {
		t.Fatal(err)
	}
	obs := playBridgeHandshake(t, f, tools, VendorClaude)
	for _, want := range []string{toolGatedStartup} {
		if !slices.Contains(obs.listed, want) {
			t.Errorf("%s not listed during the handshake (listed: %v)", want, obs.listed)
		}
	}

	// A token minted outside a spawn carries no identity: with no session
	// row to read, nothing vendor- or workspace-specific is served.
	secret, mintErr := tools.tokens.mint("bridge-handshake-plain", vendorSessionRole)
	if mintErr != nil {
		t.Fatal(mintErr)
	}
	binding, attachErr := tools.Attach(secret.Reveal())
	if attachErr != nil {
		t.Fatal(attachErr)
	}
	views, listErr := tools.List(t.Context(), binding)
	if listErr != nil {
		t.Fatal(listErr)
	}
	for _, view := range views {
		if view.Name == "approve" || view.Name == toolGatedStartup {
			t.Errorf("%s listed for a binding of unknown identity with no session row", view.Name)
		}
	}
}

// SessionInstructions resolve the workspace from the binding during the
// startup handshake, so the memory overview reaches initialize before the
// session row commits (FUG-194).
func TestStartupInstructionsResolveTheWorkspaceBeforeTheRowCommits(t *testing.T) {
	t.Parallel()
	f := newMemoryToolFixture(t, vendorstore.ApprovalAuto)
	ctx := t.Context()
	if _, err := f.memStore.Add(ctx, &workspacememory.AddInput{
		WorkspaceID: f.wsA, Kind: workspacememory.KindPinned,
		Label:   "startup-pin",
		Summary: "Pinned before the session row commits.",
		Body:    "The overview must reach initialize from the minted workspace.",
		Author:  workspacememory.AuthorUser,
		Provenance: workspacememory.Provenance{
			Principal: string(KindApp), SessionID: testMemorySeedSession,
		},
	}); err != nil {
		t.Fatal(err)
	}
	pending := func(sessionID, workspaceID string) SessionBinding {
		t.Helper()
		_, binding, err := f.tools.tokens.mintPending(&vendorstore.Session{
			ID: sessionID, Role: roleLead, Vendor: VendorClaude, WorkspaceID: workspaceID,
		})
		if err != nil {
			t.Fatal(err)
		}
		return binding
	}
	instructions, err := f.tools.Instructions(ctx, pending("startup-instr-a", f.wsA))
	if err != nil {
		t.Fatalf("Instructions before the row commits: %v", err)
	}
	if !strings.Contains(instructions, "startup-pin") {
		t.Fatalf("Instructions = %q, want the overview of the minted workspace", instructions)
	}
	empty, err := f.tools.Instructions(ctx, pending("startup-instr-b", f.wsB))
	if err != nil {
		t.Fatalf("Instructions of the empty workspace: %v", err)
	}
	if !strings.HasPrefix(empty, memoryInstructionsPreamble) || strings.Contains(empty, "startup-pin") {
		t.Fatalf("Instructions of another workspace = %q, want the preamble only", empty)
	}
}
