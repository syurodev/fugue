package app

import (
	"testing"
)

// FUG-178: the renderer keeps a pending request only when its incarnation is
// the topic's, so the interaction owner must run under the host incarnation
// the event hub stamps on the topic.
func TestInteractionTicketsCarryTheTopicIncarnation(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	f.sendCanUseTool(t, "incarnation", "req-cli-inc")
	var pending []PendingInteractionView
	awaitActor(t, func() bool {
		var err error
		pending, _, err = f.inter.ListPending(t.Context(), testAppPrincipal)
		return err == nil && len(pending) == 1
	})
	if got, want := pending[0].Incarnation, sub.Incarnation(); got != want {
		t.Fatalf("pending request incarnation = %q, topic incarnation = %q; the app drops the request", got, want)
	}
	if got, want := f.inter.Incarnation(), sub.Incarnation(); got != want {
		t.Fatalf("interaction owner incarnation = %q, host incarnation = %q", got, want)
	}
	f.answerDeny(t, "cmd-incarnation", pending[0].RequestID, "no")
	awaitActor(t, func() bool {
		pending, _, err := f.inter.ListPending(t.Context(), testAppPrincipal)
		return err == nil && len(pending) == 0
	})
}
