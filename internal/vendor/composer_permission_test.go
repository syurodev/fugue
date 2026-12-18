package vendor

import (
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// Ported from the permission chip cases of draftModel.test.ts.

const (
	permDefault = "default"
	permAuto    = "auto"
	permPlan    = "plan"
)

func permissionModes() []ModeInfo {
	return []ModeInfo{{ID: permDefault, Label: "Ask"}, {ID: permAuto, Label: permAuto, AutoApproves: true}, {ID: permPlan, Label: "Plan"}}
}

func modeIDs(modes []ModeInfo) []string {
	out := make([]string, 0, len(modes))
	for _, m := range modes {
		out = append(out, m.ID)
	}
	return out
}

func TestPermissionOptionsAreCutToTheSessionsList(t *testing.T) {
	t.Parallel()
	all := permissionModes()
	if diff := cmp.Diff([]string{permDefault, permAuto, permPlan}, modeIDs(PermissionOptions(all, nil))); diff != "" {
		t.Errorf("whole allowlist (-want +got):\n%s", diff)
	}
	if diff := cmp.Diff([]string{permDefault, permPlan}, modeIDs(PermissionOptions(all, []string{permPlan, permDefault}))); diff != "" {
		t.Errorf("cut list, in the vendor's order (-want +got):\n%s", diff)
	}
}

func TestPermissionChipLabelsAndWarnings(t *testing.T) {
	t.Parallel()
	all := permissionModes()
	cases := []struct {
		name               string
		effective, pending string
		started            bool
		want               PermissionChip
	}{
		{"a draft that chose nothing", "", "", false, PermissionChip{Label: "Vendor default", Tooltip: permissionTooltip}},
		{"an auto-approving mode warns", permAuto, "", false, PermissionChip{Label: permAuto, AutoApproves: true, Tooltip: AutoApprovesTooltip}},
		{"a pending mode is faint with an ellipsis", permDefault, permPlan, true, PermissionChip{Label: "Plan…", Pending: true, Tooltip: permissionTooltip}},
		{"a mode outside the options reads as raw text", "bypass", "", true, PermissionChip{Label: "bypass", Tooltip: permissionTooltip}},
	}
	for _, tc := range cases {
		if diff := cmp.Diff(tc.want, NewPermissionChip(all, ModeSwitchImmediate, tc.effective, tc.pending, tc.started)); diff != "" {
			t.Errorf("%s (-want +got):\n%s", tc.name, diff)
		}
	}
}

func TestPermissionChipIsReadOnlyOnceStartedWhenTheVendorCannotSwitch(t *testing.T) {
	t.Parallel()
	all := permissionModes()
	started := NewPermissionChip(all, "", permDefault, "", true)
	if !started.ReadOnly || started.Tooltip != ReadOnlyModeTooltip {
		t.Errorf("started chip = %+v", started)
	}
	if NewPermissionChip(all, "", permDefault, "", false).ReadOnly {
		t.Error("a draft can still choose")
	}
	if NewPermissionChip(all, ModeSwitchNextTurn, permDefault, "", true).ReadOnly {
		t.Error("a vendor that switches on the next turn is not read only")
	}
	if !slices.Contains(modeIDs(all), permAuto) {
		t.Fatal("fixture lost a mode")
	}
}
