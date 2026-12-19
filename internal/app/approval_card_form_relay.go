package app

import (
	"context"

	"github.com/syurodev/fugue/internal/interaction"
)

// fillRelayWorkspace names the session's workspace on a relayed ticket. The
// card of a secret question offers a workspace scope for saving the value, and
// a relayed binding carries no workspace of its own. A failed lookup leaves it
// empty (the scope is then disabled); it never fails the relay.
func (s *SessionToolService) fillRelayWorkspace(ctx context.Context, binding SessionBinding, spec *interaction.Spec) {
	if ws, err := s.bindingWorkspace(ctx, binding); err == nil {
		spec.Binding.WorkspaceID = ws
	}
}
