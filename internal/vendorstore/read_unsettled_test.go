package vendorstore

import "testing"

// FUG-593: only subagents and nested tool calls that never ended come back.
func TestUnsettledItemsAreTheRunsAndNestedCallsNotEnded(t *testing.T) {
	t.Parallel()
	s, _, _ := protectedStore(t)
	seedRows(t, s)
	found, err := s.UnsettledItems(t.Context(), "s")
	requireNoError(t, err)
	if got := idsOf(found); got != "run-a" {
		t.Fatalf("unsettled = %q, want the running subagent only", got)
	}
}
