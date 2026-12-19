package hostapi

import (
	"math"

	"github.com/syurodev/fugue/internal/app"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
)

// protoQuestionForms maps the answer forms of a question card to proto.
func protoQuestionForms(forms []app.QuestionForm) []*interactionv1.QuestionForm {
	out := make([]*interactionv1.QuestionForm, 0, len(forms))
	for i := range forms {
		f := &forms[i]
		opts := make([]*interactionv1.QuestionOption, 0, len(f.Options))
		for _, o := range f.Options {
			opts = append(opts, &interactionv1.QuestionOption{
				Id: o.ID, Label: o.Label, LabelTruncated: o.LabelTruncated,
				Description: o.Description, DescriptionTruncated: o.DescriptionTruncated,
			})
		}
		pf := &interactionv1.QuestionForm{
			QuestionId: f.QuestionID, Header: f.Header, HeaderTruncated: f.HeaderTruncated,
			Prompt: f.Prompt, PromptTruncated: f.PromptTruncated, Options: opts,
			MultiSelect: f.MultiSelect, AcceptsText: f.AcceptsText, Secret: f.Secret,
			MaxTextBytes:   uint32(min(max(f.MaxTextBytes, 0), math.MaxInt32)),
			TooLongMessage: f.TooLongMessage, TextPlaceholder: f.TextPlaceholder,
			Requirement: f.Requirement,
		}
		if s := f.SecretForm; s != nil {
			pf.SecretForm = &interactionv1.SecretForm{
				RequirementText: s.RequirementText, ValueLabel: s.ValueLabel, ValuePlaceholder: s.ValuePlaceholder,
				SaveLabel: s.SaveLabel, NameLabel: s.NameLabel, NamePlaceholder: s.NamePlaceholder,
				ScopeLabel: s.ScopeLabel, ScopeGlobalLabel: s.ScopeGlobalLabel,
				ScopeWorkspaceLabel: s.ScopeWorkspaceLabel, WorkspaceId: s.WorkspaceID,
				EnterModeLabel: s.EnterModeLabel, SavedModeLabel: s.SavedModeLabel,
				NoSavedSecretsText: s.NoSavedSecretsText,
			}
		}
		out = append(out, pf)
	}
	return out
}
