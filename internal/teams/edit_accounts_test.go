package teams

import (
	"errors"
	"strings"
	"testing"
)

const (
	testAccountWork  = "work"
	testAccountCodex = "codex-1"
)

// editTestAccounts resolves a fixed registry: work belongs to claude and
// codex-1 to codex, so vendor mismatches are testable.
func editTestAccounts(vendor Vendor, account string) bool {
	return (vendor == VendorClaude && account == testAccountWork) || (vendor == VendorCodex && account == testAccountCodex)
}

func TestApplyEditsAssignsAccountToRoleTasks(t *testing.T) {
	t.Parallel()
	edit := &EditSet{Version: EditSetVersion, Accounts: []AccountEdit{{Role: editTestResearchRole, Account: testAccountWork}}}
	edited, err := ApplyEdits(edit, editTestPlan(), editTestCatalog(), editTestAccounts)
	if err != nil {
		t.Fatalf("ApplyEdits: %v", err)
	}
	for i := range edited.Tasks {
		if p := edited.Tasks[i].Profile; p == nil || p.Account != testAccountWork {
			t.Fatalf("task %d profile = %+v, want account work", i, p)
		}
	}
	if _, err := ValidateProposal(edited, editTestCatalog()); err != nil {
		t.Fatalf("the edited plan does not re-validate: %v", err)
	}
}

func TestApplyEditsAccountFollowsEditedVendor(t *testing.T) {
	t.Parallel()
	edit := &EditSet{
		Version:  EditSetVersion,
		Roles:    []RoleEdit{{Name: editTestResearchRole, Vendor: VendorCodex, Model: "gpt"}},
		Accounts: []AccountEdit{{Role: editTestResearchRole, Account: testAccountCodex}},
	}
	edited, err := ApplyEdits(edit, editTestPlan(), editTestCatalog(), editTestAccounts)
	if err != nil {
		t.Fatalf("ApplyEdits: %v", err)
	}
	if p := edited.Tasks[0].Profile; p == nil || p.Account != testAccountCodex || p.Vendor != VendorCodex {
		t.Fatalf("profile = %+v, want codex account codex-1", p)
	}
}

func TestApplyEditsAccountRefusals(t *testing.T) {
	t.Parallel()
	dup := []AccountEdit{{Role: editTestResearchRole, Account: testAccountWork}, {Role: editTestResearchRole, Account: testAccountWork}}
	tests := []struct {
		name string
		acc  []AccountEdit
		want error
	}{
		{"unknown role", []AccountEdit{{Role: "ghost", Account: testAccountWork}}, ErrUnknownRole},
		{"wrong vendor", []AccountEdit{{Role: editTestResearchRole, Account: testAccountCodex}}, ErrInvalidAccount},
		{"unknown account", []AccountEdit{{Role: editTestResearchRole, Account: "nope"}}, ErrInvalidAccount},
		{"empty account", []AccountEdit{{Role: editTestResearchRole}}, ErrInvalidAccount},
		{"bad characters", []AccountEdit{{Role: editTestResearchRole, Account: "../x"}}, ErrInvalidAccount},
		{"duplicate role", dup, ErrInvalidAccount},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			_, err := ApplyEdits(&EditSet{Version: EditSetVersion, Accounts: tc.acc}, editTestPlan(), editTestCatalog(), editTestAccounts)
			if !errors.Is(err, tc.want) {
				t.Fatalf("error = %v, want %v", err, tc.want)
			}
			var ve *ValidationError
			if errors.As(err, &ve) && strings.Contains(ve.Detail, "ghost") {
				t.Fatalf("detail %q quotes the document", ve.Detail)
			}
		})
	}
}

func TestDecodeEditSetOversizedAccountsDocument(t *testing.T) {
	t.Parallel()
	doc := `{"version":1,"accounts":[` + strings.Repeat(`{"role":"r","account":"a"},`, 1000) + `{"role":"r","account":"a"}]}`
	if _, err := DecodeEditSet([]byte(doc)); !errors.Is(err, ErrInvalidSpec) {
		t.Fatalf("oversized document error = %v, want ErrInvalidSpec", err)
	}
}

// TestValidateAccountIDMatchesAccountRegistration covers the grammar: every ID
// registration accepts passes (the registry still decides existence), while
// empty, oversized, dotted-parent and separator IDs are refused.
func TestValidateAccountIDMatchesAccountRegistration(t *testing.T) {
	t.Parallel()
	for _, ok := range []string{"work", "Work", "team.a", "a-b_c.d", "default", "9lives", strings.Repeat("a", 64)} {
		if err := validateAccountID("f", ok); err != nil {
			t.Errorf("validateAccountID(%q) = %v, want accepted", ok, err)
		}
	}
	for _, bad := range []string{"", strings.Repeat("a", 65), "a..b", "../x", "a/b", `a\b`, "-x", "_x", ".x", "a b", "é"} {
		if err := validateAccountID("f", bad); !errors.Is(err, ErrInvalidAccount) {
			t.Errorf("validateAccountID(%q) = %v, want ErrInvalidAccount", bad, err)
		}
	}
}
