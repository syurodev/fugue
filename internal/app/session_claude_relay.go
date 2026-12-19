package app

// The Claude inbound control relay (FUG-188): can_use_tool and
// request_user_dialog arrive as vendor server requests and are answered with
// the user's verbatim choice through session.Resolve writing a
// control_response on the vendor's stdin (VR-05). This is the Claude
// approval surface (owner decision 2026-12-06): the bridge serves no
// approve tool, and the relay never decides for the user.

import (
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/vendor"
)

// claudeOptionAllow and claudeOptionDeny are the option ids the adapter puts
// on a relayed permission request; the vendor's own behavior labels.
const (
	claudeOptionAllow        = "allow"
	claudeOptionAllowSession = "allow_session"
	claudeOptionDeny         = "deny"
	// claudeCanUseToolMethod is the control request of a Claude tool permission.
	claudeCanUseToolMethod = "can_use_tool"
)

// isClaudeControlMethod reports whether a relayed server request is one of
// the Claude control-channel surfaces.
func isClaudeControlMethod(method string) bool {
	return method == claudeCanUseToolMethod || method == "request_user_dialog"
}

// translateClaudeRelayedOutcome maps the user's ticket to the decision the
// adapter writes back: the picked option on a permission, the answers on a
// question, and the user's note carried verbatim.
func translateClaudeRelayedOutcome(ticket *interaction.Ticket, kind vendor.ServerRequestKind) (codexRelayChoice, bool) {
	switch ticket.Outcome {
	case interaction.OutcomeAnswered:
		if kind == vendor.ServerRequestQuestion {
			return codexRelayChoice{
				decision:      vendor.Decision{Allow: true, Answers: translateCodexQuestionAnswers(ticket)},
				decisionLabel: string(interaction.OutcomeAnswered),
			}, true
		}
		if ticket.SelectedOptionID == "" {
			return codexRelayChoice{}, false
		}
		// Only the relay's own option ids decide; anything else fails closed.
		allow := ticket.SelectedOptionID == claudeOptionAllow || ticket.SelectedOptionID == claudeOptionAllowSession
		return codexRelayChoice{
			decision: vendor.Decision{
				Allow:        allow,
				AllowSession: ticket.SelectedOptionID == claudeOptionAllowSession,
				Message:      ticket.Text,
			},
			selectedOption: ticket.SelectedOptionID,
			decisionLabel:  ticket.SelectedOptionID,
			note:           ticket.Text,
		}, true
	case interaction.OutcomeDenied:
		if kind == vendor.ServerRequestQuestion {
			return codexRelayChoice{
				decision:      vendor.Decision{Allow: false},
				decisionLabel: string(interaction.OutcomeDenied),
				note:          ticket.Text,
			}, true
		}
		return codexRelayChoice{
			decision:       vendor.Decision{Allow: false, Message: ticket.Text},
			selectedOption: claudeOptionDeny,
			decisionLabel:  claudeOptionDeny,
			note:           ticket.Text,
		}, true
	case interaction.OutcomeAllowedOnce, interaction.OutcomeAllowedSession,
		interaction.OutcomeCancelled, interaction.OutcomeUnavailable, interaction.OutcomeExpired:
		// Grants, cancellation, unavailability and expiry have no verbatim
		// Claude answer; the caller resolves with the typed error instead of
		// deciding for the user.
		return codexRelayChoice{}, false
	default:
		return codexRelayChoice{}, false
	}
}

// CancelServerRequest closes the pending interaction of one vendor request the
// vendor withdrew itself (Claude control_cancel_request), so no card is left
// that nothing is waiting for.
func (s *SessionToolService) CancelServerRequest(sessionID, requestID string) {
	if s.interactions != nil {
		s.interactions.CancelVendorRequest(sessionID, requestID)
	}
}
