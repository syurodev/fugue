package app

import "github.com/syurodev/fugue/internal/interaction"

// maxTrackedApprovalTickets bounds the requested tickets held for their
// resolved events; a pending ticket is held only until it resolves, so the
// bound is a guard against a ticket that never emits one.
const maxTrackedApprovalTickets = 1024

// withApprovalTicket gives the team approval hook the ticket of a resolved
// event. A resolved event carries only the request ID, and the relay takes the
// ticket out of the owner as soon as it has the answer, so a lookup from the
// hook's goroutine can miss it; the requested event, which does carry the
// ticket, is the one place the binding is always at hand. It runs under the
// owner's mutex and takes only the leaf approvalMu.
func (s *InteractionService) withApprovalTicket(ev interaction.LifecycleEvent) interaction.LifecycleEvent {
	s.approvalMu.Lock()
	defer s.approvalMu.Unlock()
	switch ev.Kind {
	case interaction.EventRequested:
		if ev.Ticket == nil {
			return ev
		}
		if s.approvalTickets == nil || len(s.approvalTickets) >= maxTrackedApprovalTickets {
			s.approvalTickets = make(map[string]*interaction.Ticket)
		}
		s.approvalTickets[ev.Ticket.RequestID] = ev.Ticket
	case interaction.EventResolved:
		if held, ok := s.approvalTickets[ev.RequestID]; ok {
			delete(s.approvalTickets, ev.RequestID)
			ev.Ticket = held
		}
	}
	return ev
}
