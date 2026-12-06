package app

// The Claude inbound control relay (FUG-188): can_use_tool and
// request_user_dialog arrive as vendor server requests and are answered with
// the user's verbatim choice through session.Resolve writing a
// control_response on the vendor's stdin (VR-05). The permission surface
// stays the MCP approve relay — --permission-prompt-tool is unchanged; this
// branch only serves requests the CLI itself sent over its control channel.

import (
	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/vendor"
)

// claudeOptionAllow and claudeOptionDeny are the option ids the adapter puts
// on a relayed permission request; the vendor's own behavior labels.
const (
	claudeOptionAllow = "allow"
	claudeOptionDeny  = "deny"
)

// isClaudeControlMethod reports whether a relayed server request is one of
// the Claude control-channel surfaces.
func isClaudeControlMethod(method string) bool {
	return method == "can_use_tool" || method == "request_user_dialog"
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
		allow := ticket.SelectedOptionID == claudeOptionAllow
		return codexRelayChoice{
			decision:       vendor.Decision{Allow: allow, Message: ticket.Text},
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
