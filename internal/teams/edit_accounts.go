package teams

// AccountResolver reports whether accountID is a registered account of
// vendor. The host supplies it: the pure domain never reads account state, and
// authorization stays in Go (DA-E07).
type AccountResolver func(vendor Vendor, accountID string) bool

// applyAccountAssignments validates the edit's account assignments against the
// roles the edited plan resolves and writes each account onto the profile of
// every task of its role. A nil resolver refuses every assignment. Refusals
// name the role or field, never the untrusted document text.
func applyAccountAssignments(edits []AccountEdit, resolve AccountResolver, resolved map[string]Role, profiles map[string]ProfileOverride, newRoles []ProposedRole, edited *ProposalInput) error {
	if len(edits) == 0 {
		return nil
	}
	if resolve == nil {
		return &ValidationError{Field: "edits.accounts", Detail: "accounts are not assignable here", Reason: ErrAccountsUnassigned}
	}
	if len(edits) > MaxProposalRoles {
		return &ValidationError{Field: "edits.accounts", Detail: "an edit carries at most 24 account entries", Reason: ErrInvalidSpec}
	}
	assigned, err := validateAccountEdits(edits, resolve, roleVendors(resolved, profiles, newRoles))
	if err != nil {
		return err
	}
	for i := range edited.Tasks {
		account, ok := assigned[edited.Tasks[i].Role]
		if !ok {
			continue
		}
		var p ProfileOverride
		if edited.Tasks[i].Profile != nil {
			p = *edited.Tasks[i].Profile
		}
		p.Account = account
		edited.Tasks[i].Profile = &p
	}
	return nil
}

// roleVendors maps every role of the edited plan to the vendor it will run
// on: an edited profile wins over the resolved role, and new roles bring
// their own.
func roleVendors(resolved map[string]Role, profiles map[string]ProfileOverride, newRoles []ProposedRole) map[string]Vendor {
	out := make(map[string]Vendor, len(resolved)+len(newRoles))
	for name := range resolved {
		out[name] = resolved[name].Vendor
	}
	for i := range newRoles {
		out[newRoles[i].Name] = newRoles[i].Vendor
	}
	for name, p := range profiles {
		if p.Vendor != "" {
			out[name] = p.Vendor
		}
	}
	return out
}

// validateAccountEdits checks every assignment against the role's vendor and
// returns the account per role.
func validateAccountEdits(edits []AccountEdit, resolve AccountResolver, vendors map[string]Vendor) (map[string]string, error) {
	assigned := make(map[string]string, len(edits))
	for i := range edits {
		e := &edits[i]
		vendor, known := vendors[e.Role]
		if !known {
			return nil, &ValidationError{Field: "edits.accounts.role", Detail: "the role is not in the plan", Reason: ErrUnknownRole}
		}
		if _, dup := assigned[e.Role]; dup {
			return nil, &ValidationError{Field: "edits.accounts.role", Detail: "a role takes one account", Reason: ErrInvalidAccount}
		}
		if err := validateIdentifier("edits.accounts.account", e.Account, 64, ErrInvalidAccount); err != nil {
			return nil, err
		}
		if !resolve(vendor, e.Account) {
			return nil, &ValidationError{Field: "edits.accounts.account", Detail: "the account is unknown or belongs to another vendor", Reason: ErrInvalidAccount}
		}
		assigned[e.Role] = e.Account
	}
	return assigned, nil
}
