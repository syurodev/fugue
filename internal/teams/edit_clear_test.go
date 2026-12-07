package teams

import "testing"

const clearTestRole = "scout"

// TestValidateRoleEditsClearEffort asserts the clear drops the resolved
// role's effort into an explicit override, and that combining it with an
// effort is refused for resolved and new roles alike.
func TestValidateRoleEditsClearEffort(t *testing.T) {
	t.Parallel()
	resolved := map[string]Role{clearTestRole: {Name: clearTestRole, Vendor: VendorClaude, Effort: EffortHigh, Permission: PermissionRead}}
	profiles, _, err := ValidateRoleEdits([]RoleEdit{{Name: clearTestRole, ClearEffort: true}}, resolved)
	if err != nil {
		t.Fatalf("clear: %v", err)
	}
	if got := profiles[clearTestRole]; got.Effort != "" || !got.ClearEffort {
		t.Fatalf("override = %+v, want an empty effort with the clear", got)
	}
	kept, _, err := ValidateRoleEdits([]RoleEdit{{Name: clearTestRole, Model: "sonnet"}}, resolved)
	if err != nil || kept[clearTestRole].Effort != EffortHigh || kept[clearTestRole].ClearEffort {
		t.Fatalf("an edit without the field = %+v, %v, want the effort kept", kept[clearTestRole], err)
	}
	for _, name := range []string{clearTestRole, "fresh"} {
		if _, _, err := ValidateRoleEdits([]RoleEdit{{Name: name, Effort: EffortLow, ClearEffort: true}}, resolved); err == nil {
			t.Fatalf("clear with an effort on %q was accepted", name)
		}
	}
}
