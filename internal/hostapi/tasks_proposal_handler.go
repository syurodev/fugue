package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	tasksv1 "github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1"
)

// The input caps of the proposal draft: a string a client sends and the
// entries of each list. The note has its own, larger cap.
const (
	proposalMaxString = 4096
	proposalMaxList   = 64
)

const (
	proposalApprove       = "approve"
	proposalApproveEdited = "approve_edited"
	proposalSolo          = "solo"
	proposalReject        = "reject"
)

// proposalChoices lists the decisions in the card's order with the option id
// each one answers with.
func proposalChoices() []proposalChoice {
	return []proposalChoice{
		{tasksv1.ProposalChoice_PROPOSAL_CHOICE_APPROVE, proposalApprove},
		{tasksv1.ProposalChoice_PROPOSAL_CHOICE_APPROVE_EDITED, proposalApproveEdited},
		{tasksv1.ProposalChoice_PROPOSAL_CHOICE_SOLO, proposalSolo},
		{tasksv1.ProposalChoice_PROPOSAL_CHOICE_REJECT, proposalReject},
	}
}

type proposalChoice struct {
	choice tasksv1.ProposalChoice
	id     string
}

// proposalChoiceID is the option id of a wire decision; false for none.
func proposalChoiceID(c tasksv1.ProposalChoice) (string, bool) {
	for _, pc := range proposalChoices() {
		if pc.choice == c {
			return pc.id, true
		}
	}
	return "", false
}

// proposalService is the tasks service of a local principal, with the
// principal the vendor reads need.
func (h *tasksHandler) proposalService(ctx context.Context) (*app.TasksService, string, error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "the team proposal")
	if authErr != nil {
		return nil, "", authErr
	}
	provider, ok := h.backend.(tasksProvider)
	if !ok {
		return nil, "", toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the tasks service is unavailable"))
	}
	svc, err := provider.TasksService()
	if err != nil {
		return nil, "", toConnectError(ctx, h.backend, err)
	}
	return svc, principal, nil
}

// GetProposalDraft draws the pending proposal of a team with the owner's
// edits applied (FUG-403). It changes nothing.
func (h *tasksHandler) GetProposalDraft(ctx context.Context, req *connect.Request[tasksv1.GetProposalDraftRequest]) (*connect.Response[tasksv1.GetProposalDraftResponse], error) {
	svc, principal, err := h.proposalService(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	edits, err := proposalRequestEdits(m.GetTeamId(), m.GetRequestId(), m.GetEdits())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	res, err := svc.ProposalDraft(ctx, principal, m.GetTeamId(), m.GetRequestId(), edits)
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&tasksv1.GetProposalDraftResponse{Draft: protoProposalDraft(m.GetTeamId(), m.GetRequestId(), &res)}), nil
}

// BuildProposalAnswer builds and checks the answer text of a decision on a
// pending proposal. The client sends it through InteractionService.Answer; no
// team starts here.
func (h *tasksHandler) BuildProposalAnswer(ctx context.Context, req *connect.Request[tasksv1.BuildProposalAnswerRequest]) (*connect.Response[tasksv1.BuildProposalAnswerResponse], error) {
	svc, principal, err := h.proposalService(ctx)
	if err != nil {
		return nil, err
	}
	m := req.Msg
	choice, known := proposalChoiceID(m.GetChoice())
	if !known {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "choice is required"))
	}
	edits, err := proposalRequestEdits(m.GetTeamId(), m.GetRequestId(), m.GetEdits())
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	if len(m.GetNote()) > 4*app.MaxProposalNoteBytes {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.TasksProposalTooLarge, "the note is over 4 KiB"))
	}
	res, err := svc.ProposalAnswer(ctx, principal, &app.ProposalAnswerQuery{
		TeamID: m.GetTeamId(), RequestID: m.GetRequestId(), Choice: choice, Note: m.GetNote(), Edits: edits,
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	return connect.NewResponse(&tasksv1.BuildProposalAnswerResponse{QuestionId: res.QuestionID, OptionId: res.OptionID, Text: res.Text}), nil
}

func proposalTooLong(values ...string) bool {
	for _, v := range values {
		if len(v) > proposalMaxString {
			return true
		}
	}
	return false
}

// proposalRequestEdits checks the ids of a proposal request and maps its edits.
func proposalRequestEdits(teamID, requestID string, e *tasksv1.ProposalEdits) (*app.ProposalEdits, error) {
	if proposalTooLong(teamID, requestID) {
		return nil, errcode.New(errcode.InvalidArgument, "a proposal request value is too long")
	}
	return proposalEditsOf(e)
}

var errProposalValueTooLong = errcode.New(errcode.InvalidArgument, "a proposal edit value is too long")

// proposalEditsOf maps the wire edits onto the rules' input, refusing a value
// or a list over its cap.
func proposalEditsOf(e *tasksv1.ProposalEdits) (*app.ProposalEdits, error) {
	out := &app.ProposalEdits{}
	if e == nil {
		return out, nil
	}
	if proposalListsTooLong(e) || proposalTooLong(e.RemovedTasks...) || proposalTooLong(e.GetWorkItems().GetKeys()...) || proposalTooLong(e.GetBase()) {
		return nil, errProposalValueTooLong
	}
	if err := mapProposalLists(e, out); err != nil {
		return nil, err
	}
	out.Removed, out.Base = e.RemovedTasks, e.Base
	if e.WorkItems != nil {
		out.WorkItemsSet, out.WorkItems = true, e.WorkItems.Keys
	}
	out.MaxAgents, out.MaxDurationSeconds = intOf(e.MaxAgents), intOf(e.MaxDurationSeconds)
	return out, nil
}

// proposalListsTooLong reports whether a list of the wire edits is over its cap.
func proposalListsTooLong(e *tasksv1.ProposalEdits) bool {
	for _, n := range []int{len(e.Roles), len(e.RemovedTasks), len(e.AddedAgents), len(e.TaskWorkItems), len(e.TaskRepos), len(e.GetWorkItems().GetKeys())} {
		if n > proposalMaxList {
			return true
		}
	}
	return false
}

func intOf(v *int32) *int {
	if v == nil {
		return nil
	}
	n := int(*v)
	return &n
}

// mapProposalLists maps the repeated message fields of the wire edits.
func mapProposalLists(e *tasksv1.ProposalEdits, out *app.ProposalEdits) error {
	for _, r := range e.Roles {
		if proposalTooLong(r.GetName(), r.GetModel(), r.GetEffort()) {
			return errProposalValueTooLong
		}
		out.Roles = append(out.Roles, app.ProposalRoleEdit{Name: r.GetName(), Model: r.Model, Effort: r.Effort})
	}
	for _, a := range e.AddedAgents {
		if proposalTooLong(a.GetRole(), a.GetRepo()) || len(a.GetGoal()) > 4*proposalMaxString {
			return errProposalValueTooLong
		}
		out.Added = append(out.Added, app.ProposalAddedAgent{Role: a.GetRole(), Goal: a.GetGoal(), Repo: a.GetRepo()})
	}
	for _, w := range e.TaskWorkItems {
		if proposalTooLong(w.GetTaskId(), w.GetWorkItem()) {
			return errProposalValueTooLong
		}
		out.TaskWorkItems = append(out.TaskWorkItems, app.ProposalTaskWorkItem{TaskID: w.GetTaskId(), WorkItem: w.GetWorkItem()})
	}
	for _, r := range e.TaskRepos {
		if proposalTooLong(r.GetTaskId(), r.GetRepo()) {
			return errProposalValueTooLong
		}
		out.TaskRepos = append(out.TaskRepos, app.ProposalTaskRepo{TaskID: r.GetTaskId(), Repo: r.GetRepo()})
	}
	return nil
}
