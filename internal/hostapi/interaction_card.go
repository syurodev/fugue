package hostapi

import (
	"math"

	"github.com/syurodev/fugue/internal/app"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
)

// protoApprovalCard maps the app-level approval card to proto. The card logic
// lives in app.BuildApprovalCard.
func protoApprovalCard(c *app.ApprovalCard) *interactionv1.ApprovalCard {
	actions := make([]*interactionv1.CardAction, 0, len(c.Actions))
	for i := range c.Actions {
		actions = append(actions, protoCardAction(&c.Actions[i]))
	}
	p := &c.Preview
	out := &interactionv1.ApprovalCard{
		Title:               c.Title,
		Summary:             c.Summary,
		SummaryTruncated:    c.SummaryTruncated,
		HasHiddenCharacters: c.HasHiddenCharacters,
		HasRtlCharacters:    c.HasRTLCharacters,
		MixedScript:         c.MixedScript,
		Risk: &interactionv1.CardRisk{
			Level: c.Risk.Level, Careful: c.Risk.Careful, Label: c.Risk.Label, Tone: c.Risk.Tone,
		},
		Actions: actions,
		Preview: &interactionv1.CardPreview{
			Text: p.Text, Language: p.Language, FullInput: p.FullInput,
			FullInputIsDetail:   p.FullInputIsDetail,
			FullInputOmitted:    p.FullInputOmitted,
			HiddenFieldCount:    uint32(min(max(p.HiddenFieldCount, 0), math.MaxInt32)),
			HasHiddenCharacters: p.HasHiddenCharacters,
			HasRtlCharacters:    p.HasRTLCharacters,
			TextTruncated:       p.TextTruncated,
			FullInputTruncated:  p.FullInputTruncated,
		},
		WorkerLabel:     c.WorkerLabel,
		Prompt:          c.Prompt,
		PromptTruncated: c.PromptTruncated,

		Kind:             c.Kind,
		Heading:          c.Heading,
		Body:             c.Body,
		BodyTruncated:    c.BodyTruncated,
		Questions:        protoQuestionForms(c.Questions),
		SubmitLabel:      c.SubmitLabel,
		DenyNoteMaxBytes: uint32(min(max(c.DenyNoteMaxBytes, 0), math.MaxInt32)),
		AnsweringLabel:   c.AnsweringLabel,
		TeamProposalNote: c.TeamProposalNote,
	}
	if c.Cancel != nil {
		out.CancelAction = protoCardAction(c.Cancel)
	}
	return out
}

func protoCardAction(a *app.CardAction) *interactionv1.CardAction {
	pa := &interactionv1.CardAction{
		Id: a.ID, Label: a.Label, Outcome: a.Outcome,
		Emphasis: a.Emphasis, Explanation: a.Explanation,
	}
	if a.OptionID != "" {
		id := a.OptionID
		pa.OptionId = &id
	}
	return pa
}
