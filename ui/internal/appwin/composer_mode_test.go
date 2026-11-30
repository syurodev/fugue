package appwin

// FUG-134: the permission mode chip of the composer (desktop-app §5.7). It sits
// after the model chip, lists each vendor's own modes, starts a draft in the
// chosen one, switches a running session and shows the mode the vendor reports
// only once the vendor has confirmed.

import (
	"errors"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/pkg/client"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/session"
)

const (
	tModeDefault = "default"
	tModePlan    = "plan"
	tModeAuto    = "auto"
	tModeAccept  = "acceptEdits"
	tCodexRead   = "on-request/read-only"
	tCodexWrite  = "on-request/workspace-write"
	tAutoWarning = "Auto-approves actions; the vendor decides what still asks."

	modeSwitchImmediate = "immediate"
	tLabelDefault       = "Default"
	tLabelAccept        = "Accept edits"
	tLabelPlan          = "Plan"
	tLabelAuto          = "Auto"
	tLabelReadOnly      = "Read Only"
	tAgyAccept          = "accept-edits"
)

var errRefused = errors.New("the host refused the mode change")

func claudeModes() *client.Capability {
	return &client.Capability{
		Effort: true, PermissionModeSwitch: modeSwitchImmediate,
		PermissionModes: []string{tModeDefault, tModeAccept, tModePlan, tModeAuto, "dontAsk"},
		PermissionModeOptions: []client.PermissionModeOption{
			{ID: tModeDefault, Label: tLabelDefault},
			{ID: tModeAccept, Label: tLabelAccept},
			{ID: tModePlan, Label: tLabelPlan},
			{ID: tModeAuto, Label: tLabelAuto, AutoApproves: true},
			{ID: "dontAsk", Label: "Don't ask"},
		},
	}
}

func codexModes() *client.Capability {
	return &client.Capability{
		PermissionModeSwitch: "next_turn", PermissionModes: []string{tCodexRead, tCodexWrite},
		PermissionModeOptions: []client.PermissionModeOption{{ID: tCodexRead, Label: tLabelReadOnly}, {ID: tCodexWrite, Label: tLabelDefault}},
	}
}

func agyModes() *client.Capability {
	return &client.Capability{
		PermissionModeSwitch: modeSwitchImmediate, PermissionModes: []string{tModeDefault, tAgyAccept, tModePlan, tModeAuto},
		PermissionModeOptions: []client.PermissionModeOption{
			{ID: tModeDefault, Label: tLabelDefault},
			{ID: tAgyAccept, Label: tLabelAccept},
			{ID: tModePlan, Label: tLabelPlan},
			{ID: tModeAuto, Label: tLabelAuto, AutoApproves: true},
		},
	}
}

// modeFixture is the composer fixture with s1 running in the given mode.
func modeFixture(t *testing.T, capability *client.Capability, mode string) *composerFixture {
	t.Helper()
	fx := newComposerFixture(t, stateReady, *capability)
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{ID: "s1", Vendor: client.VendorClaude, State: stateReady, PermissionMode: mode},
	}})
	return fx
}

func (fx *composerFixture) sessionOne() *session.Session {
	sess, _ := fx.sc.sidebar.Lookup("s1")
	return &sess
}

func menuLabels(items []kit.MenuItem) []string {
	out := make([]string, 0, len(items))
	for i := range items {
		out = append(out, items[i].Label)
	}
	return out
}

func TestModeMenuListsTheVendorsOwnNamesAndChecksTheCurrentOne(t *testing.T) {
	t.Parallel()
	fx := modeFixture(t, claudeModes(), tModePlan)
	items := fx.c.sessionModeMenuItems(fx.sessionOne())
	if diff := cmp.Diff([]string{tLabelDefault, tLabelAccept, tLabelPlan, tLabelAuto, "Don't ask"}, menuLabels(items)); diff != "" {
		t.Fatalf("menu labels (-want +got):\n%s", diff)
	}
	for i := range items {
		if checked := items[i].Icon == kit.IconCheck; checked != (items[i].ID == modeMenuPrefix+tModePlan) {
			t.Fatalf("row %q checked = %v: only the current mode carries the check", items[i].Label, checked)
		}
		if strings.Contains(items[i].ID, "bypass") {
			t.Fatalf("a forbidden mode is offered: %q", items[i].ID)
		}
	}
	if !items[3].Warning || items[0].Warning || items[2].Warning {
		t.Fatal("only the auto-approving row carries the warning")
	}
}

func TestDraftChipRowPutsTheModeChipAfterTheModelChip(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, *claudeModes())
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft("")
	fx.c.draft.rootSel = testRootWeb
	items := fx.c.draftChipItems(fx.sc, false)
	if len(items) != 3 {
		t.Fatalf("draft chips = %d, want model, mode and place", len(items))
	}
	mode := items[1].Props
	if mode.Label != labelVendorDefaultMode || mode.ReadOnly || mode.TrailingIcon == "" || mode.Warning {
		t.Fatalf("mode chip = %+v, want an interactive chip showing the vendor's default", mode)
	}
	if items[2].Props.Label != testRootWeb {
		t.Fatalf("place chip moved: %+v", items[2].Props)
	}
}

func TestDraftChipRowHasNoModeChipForAVendorThatReportsNoModes(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, client.Capability{Effort: true})
	seedDraftWorkspaces(fx.sc, true)
	fx.sc.openDraft("")
	if n := len(fx.c.draftChipItems(fx.sc, false)); n != 2 {
		t.Fatalf("draft chips = %d, want only the model and place chips", n)
	}
}

func TestDraftStartCarriesTheChosenMode(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, *claudeModes())
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft("")
	fx.c.chooseDraftMode(tModePlan)
	if label, _ := fx.c.modeLabel(client.VendorClaude, fx.c.draft.mode); label != tLabelPlan {
		t.Fatalf("draft chip mode label = %q", label)
	}
	fx.c.draft.area.SetText("go")
	fx.c.submitDraft(fx.sc)
	calls := fx.awaitWrite()
	if len(calls) == 0 || calls[0].method != callStart || calls[0].mode != tModePlan {
		t.Fatalf("StartSession calls = %+v, want the chosen mode in the profile", calls)
	}
}

func TestDraftModeResetsWhenTheVendorChangesAndIsRefusedWhenNotOffered(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, *claudeModes())
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorCodex, Capability: *codexModes(), Login: client.AccountLoginLoggedIn}})
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft("")
	fx.c.chooseDraftMode(tModePlan)
	fx.c.chooseDraftVendor(fx.sc, client.VendorCodex)
	if fx.c.draft.mode != "" {
		t.Fatalf("draft mode after a vendor change = %q, want the vendor's default", fx.c.draft.mode)
	}
	fx.c.chooseDraftMode("bypassPermissions")
	fx.c.chooseDraftMode(tModePlan)
	if fx.c.draft.mode != "" {
		t.Fatalf("a mode the vendor does not offer was taken: %q", fx.c.draft.mode)
	}
	fx.c.chooseDraftMode(tCodexRead)
	if fx.c.draft.mode != tCodexRead {
		t.Fatalf("codex mode = %q", fx.c.draft.mode)
	}
}

func TestRunningSwitchPostsThenShowsPendingThenTheConfirmedMode(t *testing.T) {
	t.Parallel()
	fx := modeFixture(t, claudeModes(), tModeDefault)
	fx.c.requestMode(fx.sc, fx.sessionOne(), tModeAccept)
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if props.Label != tLabelAccept || props.Suffix != modePendingSuffix || props.Disabled {
		t.Fatalf("chip while the switch is pending = %+v, want the asked mode marked pending", props)
	}
	// The host took the command; the vendor has not confirmed yet.
	res := <-fx.poster.Results()
	if res.Kind != session.PostSetMode || res.Err != nil {
		t.Fatalf("result = %+v", res)
	}
	if calls := fx.fake.taken(); len(calls) != 1 || calls[0].method != callSetMode || calls[0].text != tModeAccept {
		t.Fatalf("calls = %+v", calls)
	}
	fx.sc.applyPostResult(res)
	if got := fx.sessionOne().PermissionMode; got != tModeAccept {
		t.Fatalf("session mode after the vendor's confirmation = %q", got)
	}
	if props = fx.c.sessionModeChipProps(fx.sessionOne()); props.Label != tLabelAccept || props.Suffix != "" {
		t.Fatalf("chip after confirmation = %+v, want the confirmed mode and no pending mark", props)
	}
}

func TestRefusedSwitchKeepsTheOldMode(t *testing.T) {
	t.Parallel()
	fx := modeFixture(t, claudeModes(), tModePlan)
	fx.fake.mu.Lock()
	fx.fake.modeErr = connect.NewError(connect.CodeFailedPrecondition, errRefused)
	fx.fake.mu.Unlock()
	fx.c.requestMode(fx.sc, fx.sessionOne(), tModeAuto)
	res := <-fx.poster.Results()
	fx.sc.applyPostResult(res)
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if props.Label != tLabelPlan || props.Suffix != "" || props.Warning {
		t.Fatalf("chip after a refusal = %+v, want the old mode", props)
	}
	if fx.state().lastErr == "" {
		t.Fatal("a refused switch must say so")
	}
}

func TestNextTurnSwitchStaysPendingUntilTheVendorReportsTheMode(t *testing.T) {
	t.Parallel()
	fx := modeFixture(t, codexModes(), tCodexWrite)
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{ID: "s1", Vendor: client.VendorCodex, State: stateReady, PermissionMode: tCodexWrite},
	}})
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorCodex, Capability: *codexModes()}})
	fx.fake.mu.Lock()
	fx.fake.modeAnswer = &vendorsv1.VendorSession{SessionId: "s1", PermissionMode: tCodexWrite, PendingPermissionMode: tCodexRead}
	fx.fake.mu.Unlock()
	fx.c.requestMode(fx.sc, fx.sessionOne(), tCodexRead)
	fx.sc.applyPostResult(<-fx.poster.Results())
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if props.Label != tLabelReadOnly || props.Suffix != modePendingSuffix {
		t.Fatalf("chip after the answer = %+v, want Read Only still pending", props)
	}
	if got := fx.sessionOne().PermissionMode; got != tCodexWrite {
		t.Fatalf("session mode = %q, want the old mode until Codex accepts a turn", got)
	}
	// Codex accepts the next turn: the topic reports the new mode.
	if err := fx.sc.sidebar.ApplyEvent(session.EventSessionStateChanged, []byte(`{"session_id":"s1","state":"ready","permission_mode":"`+tCodexRead+`"}`)); err != nil {
		t.Fatal(err)
	}
	props = fx.c.sessionModeChipProps(fx.sessionOne())
	if props.Label != tLabelReadOnly || props.Suffix != "" {
		t.Fatalf("chip after the vendor reported the mode = %+v", props)
	}
}

func TestChipIsReadOnlyWhereTheVendorCannotSwitch(t *testing.T) {
	t.Parallel()
	capability := claudeModes()
	capability.PermissionModeSwitch = ""
	fx := modeFixture(t, capability, tModePlan)
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if !props.ReadOnly || props.Tooltip != modeFixedTooltip || props.Label != tLabelPlan || props.TrailingIcon != "" {
		t.Fatalf("chip = %+v, want a read-only chip with a tooltip", props)
	}
	capability.PermissionModeSwitch = modeSwitchImmediate
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorClaude, Capability: *capability}})
	if props = fx.c.sessionModeChipProps(fx.sessionOne()); props.ReadOnly {
		t.Fatal("a vendor that switches gets an interactive chip")
	}
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{ID: "s1", Vendor: client.VendorClaude, State: stateClosed, PermissionMode: tModePlan}}})
	if props = fx.c.sessionModeChipProps(fx.sessionOne()); !props.ReadOnly {
		t.Fatal("a closed session cannot switch")
	}
}

func TestAutoModeIsWarnedOnTheChipWithATooltip(t *testing.T) {
	t.Parallel()
	fx := modeFixture(t, claudeModes(), tModeAuto)
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if !props.Warning || props.Tooltip != tAutoWarning || props.Label != tLabelAuto {
		t.Fatalf("chip in auto = %+v, want the warning style and tooltip", props)
	}
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{ID: "s1", Vendor: client.VendorClaude, State: stateReady, PermissionMode: tModePlan}}})
	if fx.c.sessionModeChipProps(fx.sessionOne()).Warning {
		t.Fatal("a mode that asks is not warned")
	}
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft("")
	fx.c.chooseDraftMode(tModeAuto)
	if props = fx.c.draftModeChipProps(false); !props.Warning || props.Tooltip != tAutoWarning {
		t.Fatalf("draft chip with auto chosen = %+v", props)
	}
}

func TestAModeOutsideTheListShowsAsReportedAndIsNotSelectable(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, *codexModes())
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{
		{ID: "s1", Vendor: client.VendorCodex, State: stateReady, PermissionMode: "never/danger-full-access"},
	}})
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorCodex, Capability: *codexModes()}})
	props := fx.c.sessionModeChipProps(fx.sessionOne())
	if props.Label != "never/danger-full-access" || props.Warning {
		t.Fatalf("chip = %+v, want the reported mode as is", props)
	}
	for _, it := range fx.c.sessionModeMenuItems(fx.sessionOne()) {
		if it.ID == modeMenuPrefix+"never/danger-full-access" && !it.Disabled {
			t.Fatal("a mode outside the list must not be selectable")
		}
	}
	fx.c.requestMode(fx.sc, fx.sessionOne(), "never/danger-full-access")
	fx.c.requestMode(fx.sc, fx.sessionOne(), "bypassPermissions")
	if calls := fx.fake.taken(); len(calls) != 0 {
		t.Fatalf("a forbidden mode reached the host: %+v", calls)
	}
}

func TestAgyOffersOnlyTheModesItAdvertisedForTheSession(t *testing.T) {
	t.Parallel()
	fx := newComposerFixture(t, stateReady, *agyModes())
	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{
		ID: "s1", Vendor: client.VendorAGY, State: stateReady, PermissionMode: tModeDefault,
		AvailablePermissionModes: []string{tModeDefault, tAgyAccept, tModePlan},
	}}})
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorAGY, Capability: *agyModes()}})
	if diff := cmp.Diff([]string{"Default", "Accept edits", "Plan"}, menuLabels(fx.c.sessionModeMenuItems(fx.sessionOne()))); diff != "" {
		t.Fatalf("agy menu (-want +got):\n%s", diff)
	}
}

// The auto row carries the chip's own warning as its tooltip, in the session
// menu and in the draft menu, for Claude and for agy; no other row has one.
func TestAutoRowsCarryTheWarningTooltip(t *testing.T) {
	t.Parallel()
	check := func(what string, items []kit.MenuItem) {
		t.Helper()
		warned := 0
		for i := range items {
			if items[i].Tooltip != "" {
				warned++
				if items[i].Tooltip != tAutoWarning || !items[i].Warning {
					t.Fatalf("%s: row %q tooltip = %q (warning %v)", what, items[i].Label, items[i].Tooltip, items[i].Warning)
				}
			} else if items[i].Warning {
				t.Fatalf("%s: row %q is warned without a tooltip", what, items[i].Label)
			}
		}
		if warned != 1 {
			t.Fatalf("%s: %d rows with a tooltip, want exactly the auto row", what, warned)
		}
	}
	fx := modeFixture(t, claudeModes(), tModePlan)
	check("claude session menu", fx.c.sessionModeMenuItems(fx.sessionOne()))
	seedDraftWorkspaces(fx.sc, false)
	fx.sc.openDraft("")
	check("claude draft menu", fx.c.draftModeMenuItems())

	fx.sc.sidebar.ApplyList(client.SessionList{Sessions: []client.Session{{ID: "s1", Vendor: client.VendorClaude, State: stateReady}, {ID: "s2", Vendor: client.VendorAGY, State: stateReady, PermissionMode: tModeDefault}}})
	fx.c.applyProbes([]client.VendorProbe{{Vendor: client.VendorAGY, Capability: *agyModes()}})
	agy, _ := fx.sc.sidebar.Lookup("s2")
	check("agy session menu", fx.c.sessionModeMenuItems(&agy))
}
