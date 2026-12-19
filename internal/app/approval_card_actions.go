package app

import (
	"slices"
	"strconv"

	"github.com/syurodev/fugue/internal/interaction"
)

// cardActions lists the one-click answers of a confirm card in display order.
// A native confirm answers with outcomes; a relayed vendor approval answers
// with its own options (outcome=answered plus the vendor's option id), mapped
// by kind so a vendor's "always allow" is never labelled "Allow once".
func cardActions(v *PendingInteractionView, careful bool) []CardAction {
	if len(v.Options) > 0 && slices.Contains(v.OfferedOutcomes, string(interaction.OutcomeAnswered)) {
		return relayedActions(v, careful)
	}
	return nativeActions(v, careful)
}

func nativeActions(v *PendingInteractionView, careful bool) []CardAction {
	offered := func(o interaction.Outcome) bool { return slices.Contains(v.OfferedOutcomes, string(o)) }
	var out []CardAction
	if offered(interaction.OutcomeAllowedOnce) {
		out = append(out, CardAction{ID: CardActionAllowOnce, Outcome: string(interaction.OutcomeAllowedOnce)})
	}
	if offered(interaction.OutcomeAllowedSession) {
		label, _, _ := escapeInvisible(v.GrantScopeLabel, cardExplainMaxBytes)
		out = append(out, CardAction{ID: CardActionAllowSession, Outcome: string(interaction.OutcomeAllowedSession), Explanation: label})
	}
	if offered(interaction.OutcomeDenied) {
		out = append(out, CardAction{ID: CardActionDeny, Outcome: string(interaction.OutcomeDenied)})
	}
	return finishActions(out, careful)
}

// relayedActions maps each vendor option to an action. Deny and cancel answer
// with the vendor's own option too: some vendors (agy) accept no bare denial.
// A vendor that offers no deny-kind option falls back to the host's denied
// outcome when it is offered.
func relayedActions(v *PendingInteractionView, careful bool) []CardAction {
	var out []CardAction
	denied := false
	for _, opt := range v.Options {
		kind := relayedOptionKind(opt)
		a := CardAction{
			ID: kind, Outcome: string(interaction.OutcomeAnswered), OptionID: opt.ID,
			Explanation: relayedExplanation(opt, kind),
		}
		if kind == CardActionDeny || kind == CardActionDenyAlways {
			denied = true
		}
		if kind == CardActionOther {
			a.Label, _, _ = escapeInvisible(opt.Label, cardShortMaxBytes)
			if a.Label == "" {
				a.Label, _, _ = escapeInvisible(opt.ID, cardShortMaxBytes)
			}
		}
		out = append(out, a)
	}
	if !denied && slices.Contains(v.OfferedOutcomes, string(interaction.OutcomeDenied)) {
		out = append(out, CardAction{ID: CardActionDeny, Outcome: string(interaction.OutcomeDenied)})
	}
	return finishActions(out, careful)
}

// relayedOptionKind classifies a vendor option: by the ACP kind carried in its
// description (allow_once, allow_always, reject_once, reject_always), else by
// the ids the codex and claude adapters use.
func relayedOptionKind(opt InteractionOption) string {
	switch opt.Description {
	case "allow_once":
		return CardActionAllowOnce
	case "allow_always":
		return CardActionAllowAlways
	case "reject_once":
		return CardActionDeny
	case "reject_always":
		return CardActionDenyAlways
	}
	switch opt.ID {
	case "allow", "accept", "turn":
		return CardActionAllowOnce
	case "allow_session", "acceptForSession", "session", "accept_session":
		return CardActionAllowSession
	case "accept_always", "acceptWithExecpolicyAmendment":
		return CardActionAllowAlways
	case "deny", "decline":
		return CardActionDeny
	case CardActionCancel:
		return CardActionCancel
	}
	return CardActionOther
}

// relayedExplanation is the vendor's own words on a grant wider than once or
// on an unknown option; a bare ACP kind is not prose, so it is not shown.
func relayedExplanation(opt InteractionOption, kind string) string {
	switch kind {
	case CardActionAllowSession, CardActionAllowAlways, CardActionOther:
	default:
		return ""
	}
	switch opt.Description {
	case "allow_once", "allow_always", "reject_once", "reject_always":
		return ""
	}
	s, _, _ := escapeInvisible(opt.Description, cardExplainMaxBytes)
	return s
}

func cardActionRank(id string) int {
	switch id {
	case CardActionAllowOnce:
		return 0
	case CardActionAllowSession:
		return 1
	case CardActionAllowAlways:
		return 2
	case CardActionOther:
		return 3
	case CardActionDeny:
		return 4
	case CardActionDenyAlways:
		return 5
	default:
		return 6
	}
}

func cardActionLabel(id string) string {
	switch id {
	case CardActionAllowOnce:
		return "Allow once"
	case CardActionAllowSession:
		return "Allow for session"
	case CardActionAllowAlways:
		return "Always allow"
	case CardActionDeny:
		return "Deny"
	case CardActionDenyAlways:
		return "Always deny"
	default:
		return "Cancel"
	}
}

// finishActions orders the actions, gives each its label and emphasis, and
// makes the ids unique. Allow once is loud unless a wider grant stands beside
// it on a calm request; no grant wider than once is primary on a careful one.
func finishActions(actions []CardAction, careful bool) []CardAction {
	slices.SortStableFunc(actions, func(a, b CardAction) int { return cardActionRank(a.ID) - cardActionRank(b.ID) })
	wider := slices.ContainsFunc(actions, func(a CardAction) bool {
		return a.ID == CardActionAllowSession || a.ID == CardActionAllowAlways
	})
	seen := map[string]int{}
	for i := range actions {
		a := &actions[i]
		if a.Label == "" {
			a.Label = cardActionLabel(a.ID)
		}
		a.Emphasis = cardEmphasis(a.ID, careful, wider)
		seen[a.ID]++
		if n := seen[a.ID]; n > 1 {
			a.ID += "_" + strconv.Itoa(n)
		}
	}
	return actions
}

func cardEmphasis(id string, careful, wider bool) string {
	switch id {
	case CardActionAllowOnce:
		if careful || wider {
			return CardEmphasisSecondary
		}
		return CardEmphasisPrimary
	case CardActionAllowSession:
		if careful {
			return CardEmphasisBordered
		}
		return CardEmphasisPrimary
	case CardActionDeny, CardActionDenyAlways:
		return CardEmphasisDanger
	default: // always allow, cancel and unknown options are never primary
		return CardEmphasisBordered
	}
}
