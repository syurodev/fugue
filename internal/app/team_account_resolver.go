package app

import "github.com/syurodev/fugue/internal/teams"

// accountResolver lets approve-with-edits assign an account to a role (DA-E07).
// The host checks the account against its own registry, so a client claim
// never grants an account. Without a wired account service it resolves nothing
// and every assignment is refused.
func (s *TeamProposalService) accountResolver() teams.AccountResolver {
	if s.accounts == nil || s.accounts.accounts == nil {
		return nil
	}
	registry := s.accounts.accounts
	return func(vendorName teams.Vendor, accountID string) bool {
		_, ok := registry.AccountByID(string(vendorName), accountID)
		return ok
	}
}
