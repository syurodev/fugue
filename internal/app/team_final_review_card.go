package app

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const teamFinalReviewToolName = "fugue_team_final_review"

type teamFinalReviewResolver interface {
	validateTeamFinalReviewAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error
	applyTeamFinalReviewAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error
}

// SetTeamFinalReviewResolver wires the final user review card consumer.
func (s *InteractionService) SetTeamFinalReviewResolver(r teamFinalReviewResolver) {
	s.teamFinalReviews = r
}

func isTeamFinalReviewCard(ticket *interaction.Ticket) bool {
	return ticket != nil && ticket.Binding.ToolName == teamFinalReviewToolName
}

// maybeTriggerFinalReview checks whether an active team has finished all
// non-lead tasks with unmerged commits on its team branch; if so, it moves
// the team to TeamStateFinalReview and raises one final user review card (§9).
func (s *teamTaskService) maybeTriggerFinalReview(ctx context.Context, teamID string) {
	rec, tasks, repos, teamBranch, ok := s.readyForFinalReview(ctx, teamID)
	if !ok {
		return
	}
	payload, err := json.Marshal(struct {
		TargetBranch string `json:"target_branch"`
		TeamBranch   string `json:"team_branch"`
	}{TargetBranch: repos[0].targetBranch, TeamBranch: teamBranch})
	if err != nil {
		return
	}
	if appErr := s.appendTeamEventWithRetry(ctx, teamID, func(cur *vendorstore.TeamRecord, curTasks []vendorstore.TaskRecord) (*vendorstore.AppendTeamEventInput, error) {
		if cur.State != vendorstore.TeamStateActive || !allNonLeadTasksTerminal(curTasks) {
			return nil, errcode.New(errcode.FailedPrecondition, "team not ready for final review")
		}
		evID, idErr := s.ids.NewID()
		if idErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "generate final review event ID", idErr)
		}
		return &vendorstore.AppendTeamEventInput{
			EventID: evID, EventType: vendorstore.EventTeamFinalReview, ProtectedPayload: payload,
		}, nil
	}); appErr != nil {
		return
	}
	rec.State = vendorstore.TeamStateFinalReview
	if cardErr := s.ensureFinalReviewCard(ctx, rec, tasks, repos, teamBranch); cardErr != nil {
		slog.WarnContext(ctx, "raising final review card failed", "team_id", teamID, "error_code", string(errcode.CodeOf(cardErr)))
	}
}

func (s *teamTaskService) readyForFinalReview(
	ctx context.Context,
	teamID string,
) (rec *vendorstore.TeamRecord, tasks []vendorstore.TaskRecord, repos []finalReviewRepo, teamBranch string, ok bool) {
	if s.git == nil || s.interactions == nil || s.interactions.owner == nil {
		return nil, nil, nil, "", false
	}
	snap, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil || snap.State != vendorstore.TeamStateActive || !allNonLeadTasksTerminal(tasks) {
		return nil, nil, nil, "", false
	}
	repos, teamBranch, ok = s.finalReviewRepos(ctx, &snap, tasks)
	if !ok {
		return nil, nil, nil, "", false
	}
	return &snap, tasks, repos, teamBranch, true
}

func allNonLeadTasksTerminal(tasks []vendorstore.TaskRecord) bool {
	hasChild := false
	for i := range tasks {
		if tasks[i].HierarchyRole == vendorstore.RoleLead {
			continue
		}
		hasChild = true
		if !teamTaskTerminal(tasks[i].State) {
			return false
		}
	}
	return hasChild
}

func (s *teamTaskService) ensureFinalReviewCard(
	ctx context.Context,
	rec *vendorstore.TeamRecord,
	tasks []vendorstore.TaskRecord,
	repos []finalReviewRepo,
	teamBranch string,
) error {
	if s.interactions == nil || s.interactions.owner == nil {
		return nil
	}
	spec, err := s.finalReviewCardSpec(ctx, rec, tasks, repos, teamBranch)
	if err != nil {
		return err
	}
	return ensureRebuildableCard(s.interactions, spec)
}

func (s *teamTaskService) finalReviewCardSpec(
	ctx context.Context,
	rec *vendorstore.TeamRecord,
	tasks []vendorstore.TaskRecord,
	repos []finalReviewRepo,
	teamBranch string,
) (*interaction.Spec, error) {
	opID, err := interaction.NativeOperationKey(rec.TeamID, rec.TeamID, 2)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "key final review card", err)
	}
	body := s.buildFinalReviewBody(ctx, rec.TeamID, tasks, repos, teamBranch)
	return &interaction.Spec{
		OperationID: opID,
		Kind:        interaction.KindQuestion,
		Summary:     truncateCardText("Final review: team "+rec.TeamID, interaction.MaxSummaryBytes),
		Body:        truncateCardText(body, interaction.MaxPromptBytes),
		Questions: []interaction.Question{{
			ID:       teamDecisionQuestionID,
			Question: "Approve merging the team branch into the workspace target branch?",
			Header:   "final review",
			Options: []interaction.Option{
				{ID: decisionApprove, Label: cardOptionApproveLabel, Description: "Rebase onto latest target, rerun checks, and fast-forward merge"},
				{ID: decisionReject, Label: cardOptionRejectLabel, Description: "Return to the lead with your reason; target branch stays untouched"},
			},
		}},
		Binding: interaction.Binding{
			SessionID:       rec.SessionID,
			WorkspaceID:     rec.WorkspaceID,
			InvocationID:    rec.TeamID,
			AttemptID:       rec.TeamID,
			CheckGeneration: 2,
			ToolName:        teamFinalReviewToolName,
		},
	}, nil
}

func (s *teamTaskService) buildFinalReviewBody(
	ctx context.Context,
	teamID string,
	tasks []vendorstore.TaskRecord,
	repos []finalReviewRepo,
	teamBranch string,
) string {
	var b strings.Builder
	writeFinalReviewTargets(&b, repos, teamBranch)
	sorted := slices.Clone(tasks)
	slices.SortFunc(sorted, func(a, c vendorstore.TaskRecord) int { return strings.Compare(a.TaskID, c.TaskID) })
	for i := range sorted {
		t := &sorted[i]
		if t.HierarchyRole == vendorstore.RoleLead {
			continue
		}
		fmt.Fprintf(&b, "- %s (%s): %s\n", t.TaskID, t.CatalogRole, t.State)
	}
	covLine := s.aggregateCrossReviewSummary(ctx, teamID, sorted)
	if covLine != "" {
		fmt.Fprintf(&b, "\nCross review:\n%s\n", covLine)
	}
	for i := range repos {
		s.writeRepoDiff(ctx, &b, &repos[i], teamBranch)
	}
	return b.String()
}

// writeFinalReviewTargets opens the card body: one target line for the root,
// one per repository when the team used several.
func writeFinalReviewTargets(b *strings.Builder, repos []finalReviewRepo, teamBranch string) {
	if len(repos) == 1 && repos[0].name == "" {
		fmt.Fprintf(b, "Target: %s <- %s\n\nBranches:\n", repos[0].targetBranch, teamBranch)
		return
	}
	b.WriteString("Targets:\n")
	for i := range repos {
		name := repos[i].name
		if name == "" {
			name = "(workspace root)"
		}
		fmt.Fprintf(b, "- %s: %s <- %s\n", name, repos[i].targetBranch, teamBranch)
	}
	b.WriteString("\nBranches:\n")
}

// writeRepoDiff appends one repository's diff, labelled with its name when the
// team used several, or a pointer when it does not fit the card.
func (s *teamTaskService) writeRepoDiff(ctx context.Context, b *strings.Builder, repo *finalReviewRepo, teamBranch string) {
	label := repo.label()
	diffRes, err := s.git.DiffBetween(ctx, repo.dir, repo.targetBranch, teamBranch, interaction.MaxPromptBytes)
	if err != nil {
		fmt.Fprintf(b, "\nDiff%s unavailable (%s).\n", label, errcode.CodeOf(err))
		return
	}
	header := fmt.Sprintf("\nDiff%s (%d bytes):\n", label, diffRes.TotalBytes)
	// Link to the F10.4e diff viewer once it lands.
	if diffRes.HasMore || b.Len()+len(header)+len(diffRes.Text) > interaction.MaxPromptBytes {
		fmt.Fprintf(b, "\nFull diff%s (%d bytes) exceeds card limit; inspect `git diff %s..%s`.\n",
			label, diffRes.TotalBytes, repo.targetBranch, teamBranch)
		return
	}
	b.WriteString(header)
	b.WriteString(diffRes.Text)
}

func (s *teamTaskService) aggregateCrossReviewSummary(ctx context.Context, teamID string, tasks []vendorstore.TaskRecord) string {
	var reviewed, total, droppedLow, droppedPos int
	var modes []string
	var skips []string
	var findings int
	seenMode := make(map[string]bool)
	for i := range tasks {
		if tasks[i].HierarchyRole == vendorstore.RoleLead {
			continue
		}
		raw, found, err := s.store.OpenLatestTaskEventPayload(ctx, teamID, tasks[i].TaskID, vendorstore.EventTaskCheckCompleted)
		if err != nil || !found || len(raw) == 0 {
			continue
		}
		var cr CrossReviewReport
		if json.Unmarshal(raw, &cr) != nil || cr.Coverage.ModeLabel == "" {
			continue
		}
		reviewed += cr.Coverage.ReviewedFiles
		total += cr.Coverage.TotalFiles
		droppedLow += cr.Coverage.DroppedLowCount
		droppedPos += cr.Coverage.DroppedPositionCount
		findings += len(cr.Findings)
		if !seenMode[cr.Coverage.ModeLabel] {
			seenMode[cr.Coverage.ModeLabel] = true
			modes = append(modes, cr.Coverage.ModeLabel)
		}
		skips = append(skips, cr.Coverage.SkipReasons...)
	}
	if len(modes) == 0 {
		return ""
	}
	cov := CrossReviewCoverage{
		ReviewedFiles:        reviewed,
		TotalFiles:           total,
		ModeLabel:            strings.Join(modes, "+"),
		SkipReasons:          skips,
		DroppedLowCount:      droppedLow,
		DroppedPositionCount: droppedPos,
	}
	return fmt.Sprintf("%s; %d finding(s)", cov.Format(), findings)
}

func (s *teamTaskService) appendTeamEventWithRetry(
	ctx context.Context,
	teamID string,
	build func(*vendorstore.TeamRecord, []vendorstore.TaskRecord) (*vendorstore.AppendTeamEventInput, error),
) error {
	for attempt := range maxAppendRetries {
		rec, tasks, err := s.store.TeamSnapshot(ctx, teamID)
		if err != nil {
			return boundaryError("read team for event append", err)
		}
		ev, err := build(&rec, tasks)
		if err != nil {
			return err
		}
		if _, appErr := s.store.AppendTeamEvents(ctx, teamID, rec.LastSeq, []*vendorstore.AppendTeamEventInput{ev}); appErr != nil {
			if errors.Is(appErr, vendorstore.ErrSequenceConflict) && attempt+1 < maxAppendRetries {
				continue
			}
			return boundaryError("append team event", appErr)
		}
		return nil
	}
	return errcode.New(errcode.FailedPrecondition, "team event sequence conflict")
}
