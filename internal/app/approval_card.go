package app

import (
	"encoding/hex"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/interaction"
)

// The approval card of a pending request (FUG-415): which answers it offers,
// how loud each button is, its risk, and a display-safe preview of the input.
// A client only draws it. The host's own offered-outcome check in Answer is
// unchanged: every action here is built from the view's offers.

// Card caps (bytes, after escaping).
const (
	CardPreviewMaxBytes   = 8 << 10
	CardFullInputMaxBytes = 512 << 10
	cardPromptMaxBytes    = 1 << 10
	cardShortMaxBytes     = 128
)

// Card risk levels, action ids, emphases and preview languages.
const (
	CardRiskLow     = "low"
	CardRiskMedium  = "medium"
	CardRiskHigh    = "high"
	CardRiskUnknown = "unknown"

	CardActionAllowOnce    = "allow_once"
	CardActionAllowSession = "allow_session"
	CardActionDeny         = "deny"

	CardEmphasisPrimary   = "primary"
	CardEmphasisSecondary = "secondary"
	CardEmphasisBordered  = "bordered"
	CardEmphasisDanger    = "danger"

	CardLangShell = "sh"
	CardLangText  = "text"
	CardLangJSON  = "json"

	cardEnvDev = "dev"
)

// ApprovalCard is the card of one pending request.
type ApprovalCard struct {
	Title       string
	Risk        CardRisk
	Actions     []CardAction
	Preview     CardPreview
	WorkerLabel string
	Prompt      string
}

// CardRisk is the risk shown on a card.
type CardRisk struct {
	Level   string
	Careful bool
	Label   string
}

// CardAction is one answer button: Outcome and OptionID go to Answer as given.
type CardAction struct {
	ID          string
	Label       string
	Outcome     string
	OptionID    string
	Emphasis    string
	Explanation string
}

// CardPreview is the bounded, escaped view of the request's input.
type CardPreview struct {
	Text                string
	Language            string
	FullInput           string
	HiddenFieldCount    int
	HasHiddenCharacters bool
	Truncated           bool
}

// BuildApprovalCard works out the card of a pending request view.
func BuildApprovalCard(v *PendingInteractionView) ApprovalCard {
	title, _, _ := escapeInvisible(strings.TrimSpace(v.Tool), cardShortMaxBytes)
	card := ApprovalCard{Title: title, WorkerLabel: workerLabel(v.WorkerID)}
	if v.Kind != string(interaction.KindConfirm) {
		if card.Title == "" {
			card.Title = "Question"
		}
		prompt, _, _ := escapeInvisible(v.Summary, cardPromptMaxBytes)
		card.Prompt = "Asked you: " + prompt
		card.Risk = cardRisk(v.Risk, v.EnvTag)
		return card
	}
	if card.Title == "" {
		card.Title = "Approval request"
	}
	card.Risk = cardRisk(v.Risk, v.EnvTag)
	card.Actions = cardActions(v, card.Risk.Level == CardRiskHigh || card.Risk.Careful)
	card.Preview = cardPreview(v.Detail, v.Body)
	return card
}

func cardRisk(risk, envTag string) CardRisk {
	r := CardRisk{Level: CardRiskUnknown}
	switch strings.ToLower(risk) {
	case "read":
		r.Level = CardRiskLow
	case "write":
		r.Level = CardRiskMedium
	case "destructive", "external", "high":
		r.Level = CardRiskHigh
	}
	env := strings.ToLower(strings.TrimSpace(envTag))
	envUnusual := env != "" && env != cardEnvDev
	r.Careful = r.Level == CardRiskHigh || envUnusual
	var parts []string
	switch r.Level {
	case CardRiskLow:
		parts = append(parts, "Low risk")
	case CardRiskMedium:
		parts = append(parts, "Medium risk")
	case CardRiskHigh:
		parts = append(parts, "High risk")
	}
	if envUnusual {
		if env == "prod" || env == "production" {
			parts = append(parts, "Production")
		} else {
			shown, _, _ := escapeInvisible(env, 48)
			parts = append(parts, "Env "+shown)
		}
	}
	r.Label, _, _ = escapeInvisible(strings.Join(parts, " · "), cardShortMaxBytes)
	return r
}

func cardActions(v *PendingInteractionView, careful bool) []CardAction {
	offered := func(o interaction.Outcome) bool { return slices.Contains(v.OfferedOutcomes, string(o)) }
	var allowOnce, allowSession *CardAction
	if len(v.Options) > 0 && offered(interaction.OutcomeAnswered) {
		allowOnce = relayedAllow(v.Options)
	} else {
		if offered(interaction.OutcomeAllowedOnce) {
			allowOnce = &CardAction{Outcome: string(interaction.OutcomeAllowedOnce)}
		}
		if offered(interaction.OutcomeAllowedSession) {
			allowSession = sessionAction(v.GrantScopeLabel, careful)
		}
	}
	var out []CardAction
	if allowOnce != nil {
		allowOnce.ID, allowOnce.Label = CardActionAllowOnce, "Allow once"
		// Loud unless a session grant stands beside it on a calm request.
		allowOnce.Emphasis = CardEmphasisPrimary
		if careful || allowSession != nil {
			allowOnce.Emphasis = CardEmphasisSecondary
		}
		out = append(out, *allowOnce)
	}
	if allowSession != nil {
		out = append(out, *allowSession)
	}
	if offered(interaction.OutcomeDenied) {
		out = append(out, CardAction{
			ID: CardActionDeny, Label: "Deny",
			Outcome: string(interaction.OutcomeDenied), Emphasis: CardEmphasisDanger,
		})
	}
	return out
}

// relayedAllow is the answer of a relayed vendor approval: its allow option.
func relayedAllow(opts []InteractionOption) *CardAction {
	if !slices.ContainsFunc(opts, func(o InteractionOption) bool { return o.ID == approveOptionAllow }) {
		return nil
	}
	return &CardAction{Outcome: string(interaction.OutcomeAnswered), OptionID: approveOptionAllow}
}

// sessionAction is Allow for session: never primary on a careful request.
func sessionAction(scopeLabel string, careful bool) *CardAction {
	label, _, _ := escapeInvisible(scopeLabel, MaxGrantScopeLabelBytes)
	a := &CardAction{
		ID: CardActionAllowSession, Label: "Allow for session",
		Outcome: string(interaction.OutcomeAllowedSession), Explanation: label,
		Emphasis: CardEmphasisPrimary,
	}
	if careful {
		a.Emphasis = CardEmphasisBordered
	}
	return a
}

// workerLabel is the display label of a vendor worker id. The id began as
// untrusted vendor wire data, so anything that is not a UUID gets no label.
func workerLabel(id string) string {
	if len(id) != 36 || id[8] != '-' || id[13] != '-' || id[18] != '-' || id[23] != '-' {
		return ""
	}
	if _, err := hex.DecodeString(strings.ReplaceAll(id, "-", "")); err != nil {
		return ""
	}
	return "agy worker " + strings.ToLower(id[:8])
}
