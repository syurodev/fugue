package claude

// AskUserQuestion over can_use_tool (FUG-321). The CLI asks the host the
// questions of Claude's AskUserQuestion tool as a can_use_tool request with
// requires_user_interaction; the Agent SDK answers it as
// {"behavior":"allow","updatedInput":{"questions":<original>,"answers":
// {"<question text>":"<answer>"}}}, a multi-select answer joining the chosen
// labels with ", " and an "Other" answer being the user's own text
// (https://code.claude.com/docs/en/agent-sdk/user-input). The normalizer
// parses the questions into the relayed card and remembers what the answer
// needs: the original questions and the question text each card id stands
// for.

import (
	"encoding/json"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	toolAskUserQuestion = "AskUserQuestion"

	// The SDK documents 1-4 questions with 2-4 options each; the card bounds
	// the untrusted text the same way the interaction owner does, so an
	// oversized question degrades to a cropped label instead of a refused
	// relay. The answer key always uses the full question text.
	maxAskQuestions       = 4
	maxAskOptions         = 20
	maxAskQuestionBytes   = 8 << 10
	maxAskHeaderBytes     = 256
	maxAskLabelBytes      = 1 << 10
	maxAskDescriptionByte = 2 << 10
	maxAskSummaryBytes    = 2 << 10
	askTruncationSuffix   = "…"

	askAnswerSeparator = ", "
)

type wireAskInput struct {
	Questions []struct {
		Question    string `json:"question"`
		Header      string `json:"header"`
		MultiSelect bool   `json:"multiSelect"`
		Options     []struct {
			Label       string `json:"label"`
			Description string `json:"description"`
		} `json:"options"`
	} `json:"questions"`
}

// askAnswerKey is what the answer of one AskUserQuestion needs to be written:
// the untouched questions array and the question text per card question id.
type askAnswerKey struct {
	questions json.RawMessage
	texts     []string
}

type askAllowPayload struct {
	Behavior     string          `json:"behavior"`
	UpdatedInput askUpdatedInput `json:"updatedInput"`
}

type askUpdatedInput struct {
	Questions json.RawMessage   `json:"questions"`
	Answers   map[string]string `json:"answers"`
}

// parseAskUserQuestion maps the AskUserQuestion input into the relayed
// questions and the answer key. It reports false when the input is not a
// well-formed question list, which keeps the generic relay.
func parseAskUserQuestion(input json.RawMessage) ([]vendor.ServerRequestQuestionItem, *askAnswerKey, bool) {
	var in wireAskInput
	if json.Unmarshal(input, &in) != nil || len(in.Questions) == 0 || len(in.Questions) > maxAskQuestions {
		return nil, nil, false
	}
	var rawQuestions struct {
		Questions json.RawMessage `json:"questions"`
	}
	if json.Unmarshal(input, &rawQuestions) != nil {
		return nil, nil, false
	}
	items := make([]vendor.ServerRequestQuestionItem, 0, len(in.Questions))
	key := &askAnswerKey{questions: rawQuestions.Questions, texts: make([]string, 0, len(in.Questions))}
	seenText := map[string]struct{}{}
	for i, q := range in.Questions {
		// The answers are keyed by question text, so an empty or repeated
		// text cannot be answered unambiguously.
		if _, dup := seenText[q.Question]; q.Question == "" || dup {
			return nil, nil, false
		}
		seenText[q.Question] = struct{}{}
		id := "q" + strconv.Itoa(i+1)
		key.texts = append(key.texts, q.Question)
		items = append(items, vendor.ServerRequestQuestionItem{
			ID:          id,
			Header:      boundAskText(q.Header, maxAskHeaderBytes),
			Question:    boundAskText(q.Question, maxAskQuestionBytes),
			Options:     askOptions(q.Options),
			MultiSelect: q.MultiSelect,
		})
	}
	return items, key, true
}

// askOptions maps one question's options; the label is the option key, so a
// chosen option reaches the answer as the model's own label, and a repeated
// label is dropped because the card needs distinct keys.
func askOptions(wire []struct {
	Label       string `json:"label"`
	Description string `json:"description"`
},
) []vendor.ServerRequestQuestionOption {
	out := make([]vendor.ServerRequestQuestionOption, 0, len(wire))
	seen := map[string]struct{}{}
	for _, o := range wire {
		if _, dup := seen[o.Label]; o.Label == "" || dup || len(out) >= maxAskOptions {
			continue
		}
		seen[o.Label] = struct{}{}
		out = append(out, vendor.ServerRequestQuestionOption{
			Key:         o.Label,
			Label:       boundAskText(o.Label, maxAskLabelBytes),
			Description: boundAskText(o.Description, maxAskDescriptionByte),
		})
	}
	return out
}

// askSummary is the one-line subject of the relayed card: the question texts.
func askSummary(items []vendor.ServerRequestQuestionItem) string {
	parts := make([]string, 0, len(items))
	for i := range items {
		parts = append(parts, items[i].Question)
	}
	return boundAskText(strings.Join(parts, "; "), maxAskSummaryBytes)
}

// boundAskText crops untrusted text to max bytes on a rune boundary.
func boundAskText(s string, limit int) string {
	if len(s) <= limit {
		return s
	}
	keep := max(limit-len(askTruncationSuffix), 0)
	for keep > 0 && (s[keep]&0xC0) == 0x80 {
		keep--
	}
	return s[:keep] + askTruncationSuffix
}

// askAnswerPayload builds the allow answer of an AskUserQuestion: the
// original questions and the answers keyed by question text. A question the
// user left unanswered has no key.
func askAnswerPayload(key *askAnswerKey, answers map[string][]string) (json.RawMessage, error) {
	byText := make(map[string]string, len(key.texts))
	for i, text := range key.texts {
		if vals := answers["q"+strconv.Itoa(i+1)]; len(vals) > 0 {
			byText[text] = strings.Join(vals, askAnswerSeparator)
		}
	}
	raw, err := json.Marshal(askAllowPayload{
		Behavior:     controlAllow,
		UpdatedInput: askUpdatedInput{Questions: key.questions, Answers: byText},
	})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode claude control answer", err)
	}
	return raw, nil
}
