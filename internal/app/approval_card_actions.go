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
	relayed := len(v.Options) > 0 && slices.Contains(v.OfferedOutcomes, string(interaction.OutcomeAnswered))
	// A relayed ticket carries no risk of its own, and a request of unknown
	// risk is no calm one: a grant wider than once is never the loud default.
	wideCareful := careful || relayed || cardRisk(v.Risk, "").Level == CardRiskUnknown
	if relayed {
		return relayedActions(v, careful, wideCareful)
	}
	return nativeActions(v, careful, wideCareful)
}

func nativeActions(v *PendingInteractionView, careful, wideCareful bool) []CardAction {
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
	return finishActions(out, careful, wideCareful)
}

// relayedActions maps each vendor option to an action. Deny and cancel answer
// with the vendor's own option too: some vendors (agy) accept no bare denial.
// A vendor that offers no deny-kind option falls back to the host's denied
// outcome when it is offered.
func relayedActions(v *PendingInteractionView, careful, wideCareful bool) []CardAction {
	var out []CardAction
	denied := false
	for _, opt := range v.Options {
		kind := relayedOptionKind(opt)
		a := CardAction{ID: kind, Outcome: string(interaction.OutcomeAnswered), OptionID: opt.ID}
		a.Explanation, a.hidden, a.rtl = relayedExplanation(opt, kind)
		if kind == CardActionDeny || kind == CardActionDenyAlways {
			denied = true
		}
		if kind == CardActionOther {
			label, hidden, rtl, _ := escapeText(opt.Label, cardShortMaxBytes, true)
			if label == "" {
				label, hidden, rtl, _ = escapeText(opt.ID, cardShortMaxBytes, true)
			}
			a.Label = label
			a.hidden, a.rtl = a.hidden || hidden, a.rtl || rtl
		}
		out = append(out, a)
	}
	// agy accepts no bare denial, and its options carry an ACP kind: without a
	// reject option the card has no way to say no, and offers none.
	if !denied && !isACPOptions(v.Options) && slices.Contains(v.OfferedOutcomes, string(interaction.OutcomeDenied)) {
		out = append(out, CardAction{ID: CardActionDeny, Outcome: string(interaction.OutcomeDenied)})
	}
	return finishActions(out, careful, wideCareful)
}

// The ACP permission option kinds, carried in an option's description.
const (
	acpAllowOnce    = "allow_once"
	acpAllowAlways  = "allow_always"
	acpRejectOnce   = "reject_once"
	acpRejectAlways = "reject_always"
)

// isACPOptions reports whether the options are ACP permission options (agy):
// each carries one of the four ACP kinds in its description.
func isACPOptions(opts []InteractionOption) bool {
	return slices.ContainsFunc(opts, func(o InteractionOption) bool {
		switch o.Description {
		case acpAllowOnce, acpAllowAlways, acpRejectOnce, acpRejectAlways:
			return true
		}
		return false
	})
}

// relayedOptionKind classifies a vendor option: by the ACP kind carried in its
// description (allow_once, allow_always, reject_once, reject_always), else by
// the ids the codex and claude adapters use.
func relayedOptionKind(opt InteractionOption) string {
	switch opt.Description {
	case acpAllowOnce:
		return CardActionAllowOnce
	case acpAllowAlways:
		return CardActionAllowAlways
	case acpRejectOnce:
		return CardActionDeny
	case acpRejectAlways:
		return CardActionDenyAlways
	}
	switch opt.ID {
	case "allow", "accept":
		return CardActionAllowOnce
	case "turn":
		return CardActionAllowTurn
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
// The flags say that hidden or right-to-left characters were escaped.
func relayedExplanation(opt InteractionOption, kind string) (s string, hidden, rtl bool) {
	switch kind {
	case CardActionAllowTurn, CardActionAllowSession, CardActionAllowAlways, CardActionOther:
	default:
		return "", false, false
	}
	switch opt.Description {
	case acpAllowOnce, acpAllowAlways, acpRejectOnce, acpRejectAlways:
		return "", false, false
	}
	s, hidden, rtl, _ = escapeText(opt.Description, cardExplainMaxBytes, true)
	return s, hidden, rtl
}

func cardActionRank(id string) int {
	switch id {
	case CardActionAllowOnce:
		return 0
	case CardActionAllowTurn:
		return 1
	case CardActionAllowSession:
		return 2
	case CardActionAllowAlways:
		return 3
	case CardActionOther:
		return 4
	case CardActionDeny:
		return 5
	case CardActionDenyAlways:
		return 6
	default:
		return 7
	}
}

func cardActionLabel(id string) string {
	switch id {
	case CardActionAllowOnce:
		return "Allow once"
	case CardActionAllowTurn:
		return "Allow for this turn"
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
// makes the ids unique. On a careful request allow once is secondary; with a
// wider grant calm enough to be loud, allow once yields to it. A grant wider
// than once is bordered whenever wideCareful (careful, relayed or unknown
// risk), never primary.
func finishActions(actions []CardAction, careful, wideCareful bool) []CardAction {
	slices.SortStableFunc(actions, func(a, b CardAction) int { return cardActionRank(a.ID) - cardActionRank(b.ID) })
	loudWider := !wideCareful && slices.ContainsFunc(actions, func(a CardAction) bool { return a.ID == CardActionAllowSession })
	seen := map[string]int{}
	for i := range actions {
		a := &actions[i]
		if a.Label == "" {
			a.Label = cardActionLabel(a.ID)
		}
		a.Emphasis = cardEmphasis(a.ID, careful || loudWider, wideCareful)
		seen[a.ID]++
		if n := seen[a.ID]; n > 1 {
			a.ID += "_" + strconv.Itoa(n)
		}
	}
	return actions
}

func cardEmphasis(id string, dimOnce, wideCareful bool) string {
	switch id {
	case CardActionAllowOnce:
		if dimOnce {
			return CardEmphasisSecondary
		}
		return CardEmphasisPrimary
	case CardActionAllowTurn, CardActionAllowSession:
		if wideCareful {
			return CardEmphasisBordered
		}
		return CardEmphasisPrimary
	case CardActionDeny, CardActionDenyAlways:
		return CardEmphasisDanger
	default: // always allow, cancel and unknown options are never primary
		return CardEmphasisBordered
	}
}
