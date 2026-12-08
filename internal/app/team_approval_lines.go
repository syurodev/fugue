package app

// F11.10b approval reference lines (§6.7, Q-178 A): when a team task's
// session raises a vendor tool approval, the team event log records
// TaskApprovalRequested; when it resolves, TaskApprovalResolved. The sealed
// payloads carry only the reference — the interaction request, the tool and
// the outcome — never the request or answer content, which stays in the
// approvals inbox (interaction §7, VR-05).

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// ObserveApproval appends the approval reference lines of one interaction
// lifecycle event. It runs off the owner's goroutine (the lifecycle hook must
// be non-blocking), so a failed append only costs the line, never the
// approval: the inbox stays the authority (VR-05).
func (s *teamTaskService) ObserveApproval(ctx context.Context, ev interaction.LifecycleEvent) {
	if s.interactions == nil {
		return
	}
	ticket := ev.Ticket
	if ticket == nil {
		// A resolved event carries only the request ID; the binding comes
		// from the ticket the owner still holds.
		lookedUp, lookupErr := s.interactions.TicketOf(ev.RequestID)
		if lookupErr != nil {
			slog.WarnContext(ctx, "looking up the resolved interaction failed", "error_code", string(errcode.CodeOf(lookupErr)))
			return
		}
		ticket = lookedUp
	}
	teamID, taskID, ok := s.teamTaskOfTicket(ctx, ticket)
	if !ok {
		return
	}
	tool := approvalReferenceTool(ticket)
	requestID := ev.RequestID
	if requestID == "" {
		requestID = ticket.RequestID
	}
	outcome := ""
	if ev.Kind == interaction.EventResolved {
		outcome = string(ev.Outcome)
	}
	payload, err := json.Marshal(taskApprovalRefPayload{RequestID: requestID, Tool: tool, Outcome: outcome})
	if err != nil {
		slog.WarnContext(ctx, "encoding the approval reference failed", "error_code", string(errcode.CodeOf(err)))
		return
	}
	evID, idErr := s.ids.NewID()
	if idErr != nil {
		slog.WarnContext(ctx, "generating the approval reference event ID failed", "error_code", string(errcode.CodeOf(idErr)))
		return
	}
	eventType := vendorstore.EventTaskApprovalRequested
	if ev.Kind == interaction.EventResolved {
		eventType = vendorstore.EventTaskApprovalResolved
	}
	in := &vendorstore.AppendTeamEventInput{EventID: evID, TaskID: taskID, EventType: eventType, ProtectedPayload: payload}
	switch err := s.appendWithRetry(ctx, teamID, in); {
	case err == nil, errors.Is(err, errTeamNotStarted):
		// A team that has not started has no thread to reference yet.
	default:
		slog.WarnContext(ctx, "recording the approval reference line failed", "team_id", teamID, "task_id", taskID, "error_code", string(errcode.CodeOf(err)))
	}
}

// relayedApprovalTool is the reference label of a relayed vendor request. The
// vendor's tool name is vendor text and the relayed binding leaves ToolName
// empty on purpose: the team card dispatch reads it, so a vendor tool named
// like a Fugue card must never land there. The summary (a tool name for
// Claude, "method: input" for others) stays in the inbox with the rest of
// the request (interaction §7, VR-05).
const relayedApprovalTool = "vendor"

// approvalReferenceTool is the tool of one reference line: Fugue's own tool
// name for a native request, a fixed label for a relayed vendor request.
func approvalReferenceTool(ticket *interaction.Ticket) string {
	if ticket.Relayed {
		return relayedApprovalTool
	}
	return ticket.Binding.ToolName
}

// appendWithRetry appends one event, re-reading the team sequence when a
// concurrent append won the race, so two lines raised together both land. A
// team whose sequence cannot be read is never appended to: the store rejects
// the placeholder sequence as invalid_argument, which hides the real cause.
func (s *teamTaskService) appendWithRetry(ctx context.Context, teamID string, in *vendorstore.AppendTeamEventInput) error {
	var err error
	for range toolLineAttempts {
		seq, seqErr := s.teamSeq(ctx, teamID)
		if seqErr != nil {
			return fmt.Errorf("read the team sequence: %w", seqErr)
		}
		if _, err = s.store.AppendTeamEvent(ctx, teamID, seq, in); err == nil {
			return nil
		}
		if !errors.Is(err, vendorstore.ErrSequenceConflict) {
			break
		}
	}
	return fmt.Errorf("append the team event: %w", err)
}

// teamTaskOfTicket resolves the team task a ticket belongs to: the binding
// names the session that raised it. Non-team sessions and Fugue's own team
// decision/question cards (unrelayed KindQuestion) record nothing — they emit
// their own team events, never tool-approval lines.
func (s *teamTaskService) teamTaskOfTicket(ctx context.Context, ticket *interaction.Ticket) (string, string, bool) {
	if ticket == nil || ticket.Binding.SessionID == "" {
		return "", "", false
	}
	if ticket.Kind == interaction.KindQuestion && !ticket.Relayed {
		return "", "", false
	}
	task, found, err := s.store.TaskForSession(ctx, ticket.Binding.SessionID)
	if err != nil || !found {
		return "", "", false
	}
	return task.TeamID, task.TaskID, true
}

// errTeamNotStarted marks a team still waiting for its first approval: it has
// no event log to append to.
var errTeamNotStarted = errcode.New(errcode.FailedPrecondition, "the team has not started")

// teamSeq reads the team's last sequence for one append. A vanished team, a
// store failure and a team that has not started each return their own error.
func (s *teamTaskService) teamSeq(ctx context.Context, teamID string) (int64, error) {
	seq, state, found, err := s.store.TeamTailSeq(ctx, teamID)
	switch {
	case err != nil:
		return 0, fmt.Errorf("read the team tail: %w", err)
	case !found:
		return 0, fmt.Errorf("%w: %s", vendorstore.ErrTeamNotFound, teamID)
	case state == vendorstore.TeamStateProposed:
		return 0, errTeamNotStarted
	}
	return seq, nil
}
