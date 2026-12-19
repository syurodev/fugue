package app

import (
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/interaction"
)

// The approval card of a pending request (FUG-415): which answers it offers,
// how loud each button is, its risk, and a display-safe preview of the input.
// A client only draws it. The host's own offered-outcome check in Answer is
// unchanged: every action here is built from the view's offers and options.

// Card caps (bytes, after escaping).
const (
	CardPreviewMaxBytes   = 8 << 10
	CardFullInputMaxBytes = 256 << 10 // the detail cap
	// CardResponseBudgetBytes bounds one ListPending response: past it a
	// request still lists but its full input is dropped (see BuildApprovalCards).
	CardResponseBudgetBytes = 24 << 20
	cardTextMaxBytes        = 2 << 10 // summary and prompt
	cardShortMaxBytes       = 128     // title, labels
	cardExplainMaxBytes     = 256

	cardEnvDev = "dev"
)

// Card risk levels, tones, action ids, emphases and preview languages.
const (
	CardRiskLow     = "low"
	CardRiskMedium  = "medium"
	CardRiskHigh    = "high"
	CardRiskUnknown = "unknown"

	CardToneInfo    = "info"
	CardToneWarning = "warning"
	CardToneDanger  = "danger"

	CardActionAllowOnce    = "allow_once"
	CardActionAllowTurn    = "allow_turn"
	CardActionAllowSession = "allow_session"
	CardActionAllowAlways  = "allow_always"
	CardActionDeny         = "deny"
	CardActionDenyAlways   = "deny_always"
	CardActionCancel       = "cancel"
	CardActionOther        = "other"

	CardEmphasisPrimary   = "primary"
	CardEmphasisSecondary = "secondary"
	CardEmphasisBordered  = "bordered"
	CardEmphasisDanger    = "danger"

	CardLangShell = "sh"
	CardLangText  = "text"
	CardLangJSON  = "json"
)

// ApprovalCard is the card of one pending request.
type ApprovalCard struct {
	Title            string
	Summary          string
	SummaryTruncated bool
	Risk             CardRisk
	Actions          []CardAction
	Preview          CardPreview
	WorkerLabel      string
	Prompt           string
	PromptTruncated  bool
	// HasHiddenCharacters and HasRTLCharacters are set when hidden or strong
	// right-to-left characters were escaped anywhere on the card: preview, full
	// input, title, summary, and vendor-written labels and explanations.
	HasHiddenCharacters bool
	HasRTLCharacters    bool
	// MixedScript is set when a token mixes scripts (e.g. Cyrillic and Latin
	// homoglyphs), carries a combining overlay mark (e.g. U+0336), or contains
	// strong right-to-left letters that can reorder surrounding text.
	MixedScript bool

	// The answer form (FUG-419): Kind and Heading on every card; the rest for
	// a question or select request. See QuestionForm.
	Kind             string
	Heading          string
	Body             string
	BodyTruncated    bool
	Questions        []QuestionForm
	Cancel           *CardAction
	SubmitLabel      string
	DenyNoteMaxBytes int
	AnsweringLabel   string
	TeamProposalNote string
}

// CardRisk is the risk shown on a card.
type CardRisk struct {
	Level   string
	Careful bool
	Label   string
	Tone    string
}

// CardAction is one answer button: Outcome and OptionID go to Answer as given.
type CardAction struct {
	ID          string
	Label       string
	Outcome     string
	OptionID    string
	Emphasis    string
	Explanation string
	// hidden and rtl: characters of Label or Explanation were escaped. They
	// feed the card-level flags and are not on the wire.
	hidden, rtl bool
}

// CardPreview is the bounded, escaped view of the request's input.
type CardPreview struct {
	Text      string
	Language  string
	FullInput string
	// FullInputIsDetail: the whole input is the request's detail byte for
	// byte (nothing escaped, nothing cut), so FullInput is left empty.
	FullInputIsDetail bool
	// FullInputOmitted: FullInput was dropped to keep the response in budget.
	FullInputOmitted    bool
	HiddenFieldCount    int
	HasHiddenCharacters bool
	// HasRTLCharacters is set when strong right-to-left characters of the text or
	// the full input were escaped (they are escaped like controls).
	HasRTLCharacters   bool
	TextTruncated      bool
	FullInputTruncated bool
}

// BuildApprovalCard works out the card of a pending request view.
func BuildApprovalCard(v *PendingInteractionView) ApprovalCard {
	title, hid, rtl, _ := escapeText(strings.TrimSpace(v.Tool), cardShortMaxBytes, true)
	card := ApprovalCard{Title: title, WorkerLabel: workerLabel(v.WorkerID), Risk: cardRisk(v.Risk, v.EnvTag)}
	card.addFlags(hid, rtl)
	card.Kind = cardKind(v)
	card.Heading = cardHeading(card.Kind)
	card.AnsweringLabel = cardAnsweringLabel
	if v.Kind != string(interaction.KindConfirm) {
		if card.Title == "" {
			card.Title = "Question"
		}
		prompt, hidden, rtl, trunc := escapeText(v.Summary, cardTextMaxBytes, true)
		card.Prompt, card.PromptTruncated = "Asked you: "+prompt, trunc
		card.addFlags(hidden, rtl)
		card.applyQuestionKind(v)
		for _, a := range card.Actions {
			card.addFlags(a.hidden, a.rtl)
		}
		card.MixedScript = cardMixedScript(v, &card)
		return card
	}
	if card.Risk.Level == CardRiskUnknown {
		switch classifyRelayedRisk(v) {
		case CardRiskMedium:
			card.Risk = cardRisk("write", v.EnvTag)
		case CardRiskHigh:
			card.Risk = cardRisk(CardRiskHigh, v.EnvTag)
		}
	}
	card.DenyNoteMaxBytes = interaction.MaxNoteBytes
	if card.Title == "" {
		card.Title = "Approval request"
	}
	if strings.TrimSpace(v.Summary) != strings.TrimSpace(v.Tool) {
		var hidden, rtl bool
		card.Summary, hidden, rtl, card.SummaryTruncated = escapeText(v.Summary, cardTextMaxBytes, true)
		card.addFlags(hidden, rtl)
	}
	card.Actions = cardActions(v, card.Risk.Careful)
	for _, a := range card.Actions {
		card.addFlags(a.hidden, a.rtl)
	}
	card.Preview = cardPreview(v.Detail, v.Body)
	card.addFlags(card.Preview.HasHiddenCharacters, card.Preview.HasRTLCharacters)
	card.MixedScript = cardMixedScript(v, &card)
	return card
}

func (c *ApprovalCard) addFlags(hidden, rtl bool) {
	c.HasHiddenCharacters = c.HasHiddenCharacters || hidden
	c.HasRTLCharacters = c.HasRTLCharacters || rtl
}

// BuildApprovalCards builds the cards of one ListPending response. Once the
// running size passes CardResponseBudgetBytes, the later requests still list
// but carry a card whose FullInput is dropped and flagged FullInputOmitted,
// which keeps the response under the client's message cap.
func BuildApprovalCards(views []PendingInteractionView) []ApprovalCard {
	cards := make([]ApprovalCard, len(views))
	used := 0
	for i := range views {
		v := &views[i]
		cards[i] = BuildApprovalCard(v)
		size := pendingViewSize(v) + len(cards[i].Summary) + len(cards[i].Preview.Text) + len(cards[i].Preview.FullInput) + cardActionsSize(cards[i].Actions) + cardFormSize(&cards[i]) + 4<<10
		if used+size > CardResponseBudgetBytes && cards[i].Preview.FullInput != "" {
			size -= len(cards[i].Preview.FullInput)
			cards[i].Preview.FullInput = ""
			cards[i].Preview.FullInputOmitted = true
		}
		used += size
	}
	return cards
}

// pendingViewSize is the bytes of the raw view that go on the wire: its long fields,
// questions, options and their labels.
func pendingViewSize(v *PendingInteractionView) int {
	n := len(v.Detail) + len(v.Body) + len(v.Summary) + len(v.GrantScopeLabel)
	for _, o := range v.Options {
		n += len(o.ID) + len(o.Label) + len(o.Description)
	}
	for i := range v.Questions {
		q := &v.Questions[i]
		n += len(q.Prompt) + len(q.Header)
		for _, o := range q.Options {
			n += len(o.ID) + len(o.Label) + len(o.Description)
		}
	}
	return n
}

func cardActionsSize(actions []CardAction) int {
	n := 0
	for i := range actions {
		n += len(actions[i].Label) + len(actions[i].OptionID) + len(actions[i].Explanation)
	}
	return n
}

func cardRisk(risk, envTag string) CardRisk {
	r := CardRisk{Level: CardRiskUnknown, Tone: CardToneInfo}
	switch strings.ToLower(risk) {
	case "read":
		r.Level = CardRiskLow
	case "write":
		r.Level, r.Tone = CardRiskMedium, CardToneWarning
	case "destructive", "external", "high":
		r.Level, r.Tone = CardRiskHigh, CardToneDanger
	}
	env := strings.ToLower(strings.TrimSpace(envTag))
	envUnusual := env != "" && env != cardEnvDev
	r.Careful = r.Level == CardRiskHigh || envUnusual
	parts := []string{riskWording(r.Level)}
	if envUnusual {
		envText, envTone := envWording(env)
		parts = append(parts, envText)
		if envTone == CardToneDanger || r.Tone == CardToneInfo {
			r.Tone = envTone
		}
	}
	r.Label, _, _ = escapeInvisible(strings.Join(slices.DeleteFunc(parts, func(p string) bool { return p == "" }), " · "), cardShortMaxBytes)
	return r
}

func riskWording(level string) string {
	switch level {
	case CardRiskLow:
		return "Low risk"
	case CardRiskMedium:
		return "Medium risk"
	case CardRiskHigh:
		return "High risk"
	default:
		return ""
	}
}

// envWording is the wording and tone of a non-dev env tag: prod is danger.
func envWording(env string) (text, tone string) {
	if env == "prod" || env == "production" {
		return "Production", CardToneDanger
	}
	shown, _, _ := escapeInvisible(env, 48)
	return "Env " + shown, CardToneWarning
}

// workerLabel is the display label of a vendor worker id. The id began as
// untrusted vendor wire data, so anything that is not a UUID gets no label.
func workerLabel(id string) string {
	if len(id) != 36 {
		return ""
	}
	for i := range len(id) {
		c := id[i]
		switch i {
		case 8, 13, 18, 23:
			if c != '-' {
				return ""
			}
		default:
			if !isHexDigit(c) {
				return ""
			}
		}
	}
	return "agy worker " + strings.ToLower(id[:8])
}

func isHexDigit(c byte) bool {
	return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
}
