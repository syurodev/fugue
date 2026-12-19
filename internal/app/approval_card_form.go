package app

import (
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/interaction"
)

// The answer form of a question or select request (FUG-419): the rules the
// Inbox applied in the client, worked out by the host so a client only draws.
// Text is escaped like the rest of the card; option ids stay raw.

// Card kinds.
const (
	CardKindConfirm      = "confirm"
	CardKindQuestion     = "question"
	CardKindSelect       = "select"
	CardKindTeamProposal = "team_proposal"
)

// Question requirements: the submit rule of one question (see the proto).
const (
	CardReqOptionOrText  = "option_or_text"
	CardReqOptionsOrText = "options_or_text"
	CardReqText          = "text"
	CardReqOption        = "option"
	CardReqOptions       = "options"
	CardReqSecret        = "secret"
	// CardReqUnanswerable: a non-secret question with neither options nor free
	// text. The form offers nothing to fill; the client shows only the cancel action.
	CardReqUnanswerable = "unanswerable"
)

// Card wording.
const (
	cardSubmitLabel      = "Submit answer"
	cardAnsweringLabel   = "Answering…"
	cardTeamProposalNote = "Team proposals are not answered in the Inbox yet."
	cardSecretEnterMode  = "Enter value"
	cardSecretSavedMode  = "Saved secret"
	cardNoSavedSecrets   = "No saved secrets are available for this request."
	cardTextHint         = "Type your answer…"
	cardSelectPrefix     = "select_"
	cardLabelDeny        = "Deny"
	cardLabelCancel      = "Cancel"
	cardOptionLabelMax   = cardExplainMaxBytes
)

// QuestionForm is one question of a question request with its answer rules.
type QuestionForm struct {
	QuestionID                       string
	Header                           string
	HeaderTruncated                  bool
	Prompt                           string
	PromptTruncated                  bool
	Options                          []QuestionFormOption
	MultiSelect, AcceptsText, Secret bool
	MaxTextBytes                     int
	TooLongMessage                   string
	TextPlaceholder                  string
	Requirement                      string
	SecretForm                       *SecretForm
}

// QuestionFormOption is one escaped choice; ID is raw.
type QuestionFormOption struct {
	ID                   string
	Label                string
	LabelTruncated       bool
	Description          string
	DescriptionTruncated bool
}

// SecretForm is the wording and rule of a secret question.
type SecretForm struct {
	RequirementText     string
	ValueLabel          string
	ValuePlaceholder    string
	SaveLabel           string
	NameLabel           string
	NamePlaceholder     string
	ScopeLabel          string
	ScopeGlobalLabel    string
	ScopeWorkspaceLabel string
	WorkspaceID         string
	EnterModeLabel      string
	SavedModeLabel      string
	NoSavedSecretsText  string
}

// cardKind is the kind of a card: a question by the team propose tool is a
// team proposal, which the Inbox does not answer.
func cardKind(v *PendingInteractionView) string {
	switch v.Kind {
	case string(interaction.KindSelect):
		return CardKindSelect
	case string(interaction.KindQuestion):
		if strings.TrimSpace(v.Tool) == teamProposeToolName {
			return CardKindTeamProposal
		}
		return CardKindQuestion
	default:
		return CardKindConfirm
	}
}

func cardHeading(kind string) string {
	switch kind {
	case CardKindQuestion:
		return "Agent question"
	case CardKindSelect:
		return "Selection required"
	case CardKindTeamProposal:
		return "Team proposal"
	default:
		return "Approval required"
	}
}

// escapeCardText escapes s for the card and records its flags.
func (c *ApprovalCard) escapeCardText(s string, maxBytes int) (string, bool) {
	out, hidden, rtl, trunc := escapeText(s, maxBytes, true)
	c.addFlags(hidden, rtl)
	return out, trunc
}

// applyQuestionKind fills what a non-confirm request carries beyond the shared
// card: the body, and for a question its form and cancel, for a select its
// option actions.
func (c *ApprovalCard) applyQuestionKind(v *PendingInteractionView) {
	c.Body, c.BodyTruncated = c.escapeCardText(v.Body, interaction.MaxPromptBytes)
	switch c.Kind {
	case CardKindQuestion:
		for i := range v.Questions {
			c.Questions = append(c.Questions, c.questionForm(&v.Questions[i], v.WorkspaceID))
		}
		cancel := questionCancelAction(v.OfferedOutcomes)
		c.Cancel = &cancel
		c.SubmitLabel = cardSubmitLabel
	case CardKindSelect:
		c.Actions = c.selectActions(v)
	case CardKindTeamProposal:
		c.TeamProposalNote = cardTeamProposalNote
	}
}

// questionCancelAction is how a question is dismissed: Deny/denied when the
// host offers denied but not cancelled, else Cancel/cancelled.
func questionCancelAction(offered []string) CardAction {
	has := func(o interaction.Outcome) bool {
		for _, x := range offered {
			if x == string(o) {
				return true
			}
		}
		return false
	}
	if !has(interaction.OutcomeCancelled) && has(interaction.OutcomeDenied) {
		return CardAction{ID: CardActionDeny, Label: cardLabelDeny, Outcome: string(interaction.OutcomeDenied), Emphasis: CardEmphasisDanger}
	}
	return CardAction{ID: CardActionCancel, Label: cardLabelCancel, Outcome: string(interaction.OutcomeCancelled), Emphasis: CardEmphasisSecondary}
}

// selectActions is one allowed_once action per option plus a deny action: the
// outcomes the host's select path accepts.
func (c *ApprovalCard) selectActions(v *PendingInteractionView) []CardAction {
	out := make([]CardAction, 0, len(v.Options)+1)
	for i, o := range v.Options {
		a := CardAction{
			ID: fmt.Sprintf("%s%d", cardSelectPrefix, i+1), Outcome: string(interaction.OutcomeAllowedOnce),
			OptionID: o.ID, Emphasis: CardEmphasisSecondary,
		}
		a.Label, a.hidden, a.rtl, _ = escapeText(o.Label, cardOptionLabelMax, true)
		a.Explanation, _ = c.escapeCardText(o.Description, cardExplainMaxBytes)
		out = append(out, a)
	}
	return append(out, CardAction{ID: CardActionDeny, Label: cardLabelDeny, Outcome: string(interaction.OutcomeDenied), Emphasis: CardEmphasisDanger})
}

func (c *ApprovalCard) questionForm(q *InteractionQuestion, workspaceID string) QuestionForm {
	f := QuestionForm{
		QuestionID: q.QuestionID, MultiSelect: q.MultiSelect, Secret: q.Secret,
		AcceptsText: q.AllowText && !q.Secret,
	}
	f.Header, f.HeaderTruncated = c.escapeCardText(q.Header, interaction.MaxPromptBytes)
	f.Prompt, f.PromptTruncated = c.escapeCardText(q.Prompt, interaction.MaxPromptBytes)
	for _, o := range q.Options {
		fo := QuestionFormOption{ID: o.ID}
		fo.Label, fo.LabelTruncated = c.escapeCardText(o.Label, cardOptionLabelMax)
		fo.Description, fo.DescriptionTruncated = c.escapeCardText(o.Description, cardTextMaxBytes)
		f.Options = append(f.Options, fo)
	}
	// Only a relayed question can be secret: validateSecretAnswerUpfront
	// rejects a secret answer on any other ticket. A future native secret
	// question must revisit this declaration and the host's rule together.
	if q.Secret {
		f.MaxTextBytes = interaction.MaxSecretAnswerBytes
		f.TooLongMessage = fmt.Sprintf("Secret exceeds the %d KiB limit.", f.MaxTextBytes/1024)
		f.Requirement = CardReqSecret
		f.SecretForm = secretForm(workspaceID, f.MaxTextBytes)
		return f
	}
	f.MaxTextBytes = interaction.MaxAnswerBytes
	f.TooLongMessage = fmt.Sprintf("Answer exceeds the %d KiB limit.", f.MaxTextBytes/1024)
	f.Requirement = questionRequirement(&f)
	if f.AcceptsText {
		f.TextPlaceholder = cardTextHint
	}
	return f
}

func questionRequirement(f *QuestionForm) string {
	switch {
	case len(f.Options) == 0 && !f.AcceptsText:
		return CardReqUnanswerable
	case len(f.Options) == 0:
		return CardReqText
	case f.AcceptsText && f.MultiSelect:
		return CardReqOptionsOrText
	case f.AcceptsText:
		return CardReqOptionOrText
	case f.MultiSelect:
		return CardReqOptions
	default:
		return CardReqOption
	}
}

func secretForm(workspaceID string, maxBytes int) *SecretForm {
	return &SecretForm{
		RequirementText: fmt.Sprintf("Pick a saved secret, or enter a value (up to %d KiB). Add a name if you want to save it.", maxBytes/1024),
		ValueLabel:      "Secret value", ValuePlaceholder: "Enter secret value",
		SaveLabel: "Save to Secret Store", NameLabel: "Secret name", NamePlaceholder: "API_TOKEN",
		ScopeLabel: "Scope", ScopeGlobalLabel: "Global", ScopeWorkspaceLabel: "Workspace",
		WorkspaceID:        workspaceID,
		EnterModeLabel:     cardSecretEnterMode,
		SavedModeLabel:     cardSecretSavedMode,
		NoSavedSecretsText: cardNoSavedSecrets,
	}
}

// cardFormSize is the bytes of every string the form and body put on the wire.
func cardFormSize(c *ApprovalCard) int {
	n := len(c.Body) + len(c.Heading) + len(c.Kind) + len(c.SubmitLabel) + len(c.AnsweringLabel) + len(c.TeamProposalNote)
	if c.Cancel != nil {
		n += len(c.Cancel.Label) + len(c.Cancel.Outcome) + len(c.Cancel.ID) + len(c.Cancel.Emphasis)
	}
	for i := range c.Questions {
		q := &c.Questions[i]
		n += len(q.QuestionID) + len(q.Header) + len(q.Prompt) + len(q.TooLongMessage) + len(q.TextPlaceholder) + len(q.Requirement)
		for _, o := range q.Options {
			n += len(o.ID) + len(o.Label) + len(o.Description)
		}
		if s := q.SecretForm; s != nil {
			n += len(s.RequirementText) + len(s.ValueLabel) + len(s.ValuePlaceholder) + len(s.SaveLabel) + len(s.NameLabel) +
				len(s.NamePlaceholder) + len(s.ScopeLabel) + len(s.ScopeGlobalLabel) + len(s.ScopeWorkspaceLabel) + len(s.WorkspaceID) +
				len(s.EnterModeLabel) + len(s.SavedModeLabel) + len(s.NoSavedSecretsText)
		}
	}
	return n
}
