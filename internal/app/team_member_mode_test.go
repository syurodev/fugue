package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const memberModeWriterTOML = "[[roles]]\nname = \"" + teamTestWriterRole + "\"\nvendor = \"claude\"\npermission = \"write\"\n"

func TestMemberModeFor(t *testing.T) {
	t.Parallel()
	read, write := string(teams.PermissionRead), string(teams.PermissionWrite)
	tests := []struct {
		name       string
		lead       *vendorstore.Session
		permission string
		want       memberMode
	}{
		{"auto lead gives a writer auto", &vendorstore.Session{ApprovalMode: vendorstore.ApprovalAuto, PermissionMode: tModeAcceptEdits}, write, memberMode{vendorstore.ApprovalAuto, tModeAcceptEdits}},
		{"ask lead gives a writer ask", &vendorstore.Session{ApprovalMode: vendorstore.ApprovalAsk}, write, memberMode{Approval: vendorstore.ApprovalAsk}},
		{"full lead gives a writer full", &vendorstore.Session{ApprovalMode: vendorstore.ApprovalFull}, write, memberMode{Approval: vendorstore.ApprovalFull}},
		{"a reader stays plan under an auto lead", &vendorstore.Session{ApprovalMode: vendorstore.ApprovalAuto, PermissionMode: "auto"}, read, memberMode{Approval: vendorstore.ApprovalPlan}},
		{"an unknown lead mode falls back to ask", &vendorstore.Session{}, write, memberMode{Approval: vendorstore.ApprovalAsk}},
		{"a missing lead falls back to ask", nil, write, memberMode{Approval: vendorstore.ApprovalAsk}},
		{"a bogus lead mode falls back to ask", &vendorstore.Session{ApprovalMode: "bogus"}, write, memberMode{Approval: vendorstore.ApprovalAsk}},
		{"a planning lead does not make its writers plan", &vendorstore.Session{ApprovalMode: vendorstore.ApprovalPlan, PermissionMode: "plan"}, write, memberMode{Approval: vendorstore.ApprovalAsk}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := memberModeFor(tt.lead, tt.permission); got != tt.want {
				t.Fatalf("memberModeFor = %+v, want %+v", got, tt.want)
			}
		})
	}
}

func TestUsableNativeModeDropsAModeTheVendorLacks(t *testing.T) {
	t.Parallel()
	allowed := []string{tModeDefault, tModeAcceptEdits}
	if got := usableNativeMode(allowed, tModeAcceptEdits); got != tModeAcceptEdits {
		t.Fatalf("allowed mode = %q", got)
	}
	for _, mode := range []string{"", "on-request", "auto"} {
		if got := usableNativeMode(allowed, mode); got != "" {
			t.Fatalf("mode %q = %q, want it dropped", mode, got)
		}
	}
}

// startedMemberModes dispatches a team of one writer and one reader under a
// lead on leadMode and returns the two session requests.
func startedMemberModes(t *testing.T, leadMode string) (writer, reader taskSessionRequest) {
	t.Helper()
	f := newDispatchFixtureWithConfig(t, true, memberModeWriterTOML, "", true)
	if leadMode != "" {
		snap, err := f.hp.vendorStore.Snapshot(t.Context(), f.session.ID)
		if err != nil {
			t.Fatal(err)
		}
		if err := f.hp.vendorStore.UpdatePolicy(t.Context(), f.session.ID, snap.PolicyRevision, leadMode); err != nil {
			t.Fatal(err)
		}
	}
	args := validTeamProposalArgs()
	args.Tasks[1].Role = teamTestWriterRole
	teamID := f.approve(t, args, decisionApprove, "")
	if err := f.disp.Dispatch(t.Context(), teamID); err != nil {
		t.Fatalf("Dispatch: %v", err)
	}
	writer, wOK := f.sessions.startFor(teamID + "." + teamTestTaskA)
	reader, rOK := f.sessions.startFor(teamID + "." + teamTestTaskB)
	if !wOK || !rOK {
		t.Fatalf("started writer %v, reader %v", wOK, rOK)
	}
	return writer, reader
}

func TestMemberInheritsTheLeadsApprovalMode(t *testing.T) {
	t.Parallel()
	for _, mode := range []string{vendorstore.ApprovalAuto, vendorstore.ApprovalAsk, vendorstore.ApprovalFull} {
		t.Run(mode, func(t *testing.T) {
			t.Parallel()
			writer, reader := startedMemberModes(t, mode)
			if writer.ApprovalMode != mode {
				t.Fatalf("writer approval = %q, want %q", writer.ApprovalMode, mode)
			}
			if reader.ApprovalMode != vendorstore.ApprovalPlan {
				t.Fatalf("reader approval = %q, want plan under a %s lead", reader.ApprovalMode, mode)
			}
		})
	}
}

// TestTaskSessionStartsInTheLeadsNativeModeOnlyWhenItsVendorAllowsIt pins the
// validation: the lead may run another vendor, whose mode names are not valid
// for this member, so the member then keeps its vendor's default.
func TestTaskSessionStartsInTheLeadsNativeModeOnlyWhenItsVendorAllowsIt(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.svc.tokens = newSessionTokens(ids.CryptoRandom{})
	for _, tt := range []struct {
		id, vendor string
		adapter    *modeAdapter
		want       string
	}{
		{"member-claude", VendorClaude, h.claude, tModeAcceptEdits},
		{"member-codex", VendorCodex, h.codex, ""},
	} {
		req := &taskSessionRequest{
			SessionID: tt.id, Vendor: tt.vendor, WorkspaceID: modeHarnessWorkspace, RootName: tRootMain,
			TeamID: "team-1", TaskID: "task-" + tt.id, Role: vendorstore.RoleMember,
			ApprovalMode: vendorstore.ApprovalAuto, PermissionMode: tModeAcceptEdits,
		}
		if err := h.svc.startTaskSession(t.Context(), req); err != nil {
			t.Fatalf("startTaskSession(%s): %v", tt.id, err)
		}
		specs := tt.adapter.startSpecs()
		if len(specs) != 1 || specs[0].PermissionMode != tt.want {
			t.Fatalf("%s start specs = %+v, want permission mode %q", tt.vendor, specs, tt.want)
		}
		snap, err := h.f.store.Snapshot(t.Context(), tt.id)
		if err != nil || snap.ApprovalMode != vendorstore.ApprovalAuto {
			t.Fatalf("%s session approval = %q, %v, want auto", tt.vendor, snap.ApprovalMode, err)
		}
	}
}

// TestProposedTeamViewCarriesTheLeadModesAndRolePermissions pins what the card
// needs to show each member's mode before approval.
func TestProposedTeamViewCarriesTheLeadModesAndRolePermissions(t *testing.T) {
	t.Parallel()
	f := newTeamFixture(t, memberModeWriterTOML, true)
	args := validTeamProposalArgs()
	args.Tasks[1].Role = teamTestWriterRole
	teamID, err := f.rt.teamProposals.Propose(t.Context(), f.session.ID, args)
	if err != nil {
		t.Fatalf("Propose: %v", err)
	}
	view, err := f.rt.tasksService.GetTeam(t.Context(), teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if view.LeadApprovalMode != vendorstore.ApprovalAuto {
		t.Fatalf("lead approval mode = %q, want auto", view.LeadApprovalMode)
	}
	want := map[string]string{
		teamID + "." + teamTestTaskA: string(teams.PermissionWrite),
		teamID + "." + teamTestTaskB: string(teams.PermissionRead),
	}
	for i := range view.Tasks {
		if perm, ok := want[view.Tasks[i].TaskID]; ok && view.Tasks[i].Permission != perm {
			t.Fatalf("task %s permission = %q, want %q", view.Tasks[i].TaskID, view.Tasks[i].Permission, perm)
		}
	}
}
