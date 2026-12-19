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
		a := &c.Actions[i]
		pa := &interactionv1.CardAction{
			Id: a.ID, Label: a.Label, Outcome: a.Outcome,
			Emphasis: a.Emphasis, Explanation: a.Explanation,
		}
		if a.OptionID != "" {
			id := a.OptionID
			pa.OptionId = &id
		}
		actions = append(actions, pa)
	}
	p := &c.Preview
	return &interactionv1.ApprovalCard{
		Title:               c.Title,
		Summary:             c.Summary,
		SummaryTruncated:    c.SummaryTruncated,
		HasHiddenCharacters: c.HasHiddenCharacters,
		HasRtlCharacters:    c.HasRTLCharacters,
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
	}
}
