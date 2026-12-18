package hostapi

import (
	"slices"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	tasksv1 "github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1"
)

// protoProposalDraft maps the drawn draft onto the wire.
func protoProposalDraft(teamID, requestID string, res *app.ProposalDraftResult) *tasksv1.ProposalDraft {
	d := res.Draft
	out := &tasksv1.ProposalDraft{
		TeamId: teamID, RequestId: requestID, AgentCount: clampUint32(d.AgentCount), MaxAgents: clampInt32(d.MaxAgents),
		MaxDurationSeconds: clampInt32(d.MaxDurationSeconds), Base: d.Base, BaseEdited: d.BaseEdited,
		AddableRoles: d.AddableRoles, MissingRepoTaskIds: d.MissingRepos, RepoBlock: d.RepoBlock, Changed: d.Changed,
	}
	if d.Problem != nil {
		code, text := errcode.Expose(d.Problem)
		out.ProblemCode, out.Problem = string(code), text
	}
	for i := range d.Roles {
		r := &d.Roles[i]
		out.Roles = append(out.Roles, &tasksv1.ProposalRole{
			Name: r.Name, Vendor: r.Vendor, Model: r.Model, Effort: r.Effort, OriginalModel: r.OriginalModel,
			OriginalEffort: r.OriginalEffort, EffortNote: r.EffortNote, Edited: r.Edited, ModelChoices: r.ModelChoices,
			EffortChoices: r.EffortChoices, EffortKnown: r.EffortKnown,
		})
	}
	for i := range d.Rows {
		r := &d.Rows[i]
		out.Nodes = append(out.Nodes, &tasksv1.ProposalNode{
			TaskId: r.ID, FullId: r.FullID, ParentTaskId: r.ParentID, Added: r.Added, Removed: r.Removed, Edited: r.Edited,
			Primary: r.Primary, Role: r.Role, Vendor: r.Vendor, Model: r.Model, Effort: r.Effort, Goal: r.Goal, Repo: r.Repo,
			WorkItem: r.WorkItem,
		})
	}
	for _, w := range d.Warnings {
		out.Warnings = append(out.Warnings, &tasksv1.ProposalWarning{Kind: w.Kind, TaskId: w.TaskID, Message: w.Message})
	}
	for _, it := range d.TeamItems {
		out.TeamItems = append(out.TeamItems, &tasksv1.ProposalTeamItem{Key: it.Key, Removed: it.Removed})
	}
	for _, pc := range proposalChoices() {
		if slices.Contains(res.Offered, pc.id) {
			out.Offered = append(out.Offered, pc.choice)
		}
	}
	return out
}
