package hostapi

import (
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
	return &interactionv1.ApprovalCard{
		Title: c.Title,
		Risk: &interactionv1.CardRisk{
			Level: c.Risk.Level, Careful: c.Risk.Careful, Label: c.Risk.Label,
		},
		Actions: actions,
		Preview: &interactionv1.CardPreview{
			Text: c.Preview.Text, Language: c.Preview.Language,
			FullInput:           c.Preview.FullInput,
			HiddenFieldCount:    uint32(c.Preview.HiddenFieldCount & 0xFFFFF),
			HasHiddenCharacters: c.Preview.HasHiddenCharacters,
			Truncated:           c.Preview.Truncated,
		},
		WorkerLabel: c.WorkerLabel,
		Prompt:      c.Prompt,
	}
}
