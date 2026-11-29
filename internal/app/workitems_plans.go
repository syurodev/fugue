package app

import (
	"context"
	"encoding/json"
	"time"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
)

const (
	planStepStatusDone       = "done"
	planStepStatusInProgress = "in_progress"
	planStepStatusPending    = "pending"
)

func (s *WorkitemsService) loadSessionPlans(ctx context.Context, item *workitems.WorkItem) []SessionPlan {
	if s.transcripts == nil || item == nil || item.VaultLocked {
		return nil
	}
	var plans []SessionPlan
	for i := range item.Links {
		lnk := &item.Links[i]
		if lnk.TargetKind != workitems.TargetSession || lnk.State != workitems.LinkStateLinked {
			continue
		}
		plan, ok := readLatestSessionPlan(ctx, s.transcripts, lnk.TargetRef)
		if ok {
			plans = append(plans, plan)
		}
	}
	return plans
}

func readLatestSessionPlan(ctx context.Context, vs *vendorstore.Store, sessionID string) (SessionPlan, bool) {
	st, payload, found, err := vs.LatestPlanItem(ctx, sessionID)
	if err != nil || !found {
		return SessionPlan{}, false
	}
	var content transcript.PlanContent
	if len(payload) > 0 {
		if json.Unmarshal(payload, &content) != nil {
			return SessionPlan{}, false
		}
	}
	steps := make([]SessionPlanStep, 0, len(content.Steps))
	current := st.Metadata.CurrentStep
	for i, text := range content.Steps {
		steps = append(steps, SessionPlanStep{
			Text:   text,
			Status: planStepStatus(int64(i)+1, current),
		})
	}
	rawTS := st.UpdatedAt
	if rawTS == "" {
		rawTS = st.CreatedAt
	}
	var updatedAt time.Time
	if rawTS != "" {
		if parsed, pErr := time.Parse(time.RFC3339Nano, rawTS); pErr == nil {
			updatedAt = parsed
		}
	}
	return SessionPlan{
		SessionID: sessionID,
		ItemID:    st.ID,
		UpdatedAt: updatedAt,
		Steps:     steps,
	}, true
}

func planStepStatus(oneBasedIdx, current int64) string {
	if current <= 0 {
		return planStepStatusPending
	}
	if oneBasedIdx < current {
		return planStepStatusDone
	}
	if oneBasedIdx == current {
		return planStepStatusInProgress
	}
	return planStepStatusPending
}
