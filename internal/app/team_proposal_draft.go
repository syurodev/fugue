package app

// The team proposal draft (FUG-403): the host reads a pending proposal with
// the owner's typed edits applied, and builds the answer text of a decision.
// The rules are pure and live in internal/teams (draft_*.go); this file reads
// the team, its pending card, the role catalog and the vendors' listings, and
// maps the rules' errors. Both reads change nothing: the answer is still sent
// through the interaction service, so who may start a team is decided there,
// as before.

import (
	"context"
	"fmt"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// The draft types the Host API maps; internal/hostapi reaches the team rules
// only through the application layer.
type (
	// ProposalEdits is the owner's typed edit of a proposal.
	ProposalEdits = teams.DraftEdits
	// ProposalRoleEdit is the owner's pick for one role.
	ProposalRoleEdit = teams.RoleChoice
	// ProposalAddedAgent is an agent added under the lead.
	ProposalAddedAgent = teams.AddedAgent
	// ProposalTaskWorkItem sets the work item of a task.
	ProposalTaskWorkItem = teams.TaskWorkItemChoice
	// ProposalTaskRepo sets the repository of a task.
	ProposalTaskRepo = teams.TaskRepoChoice
	// ProposalDraftView is the draft a client draws.
	ProposalDraftView = teams.DraftView
)

// MaxProposalNoteBytes bounds the note that travels with work solo and reject.
const MaxProposalNoteBytes = teams.NoteMaxBytes

// proposalFactsSource reads what a draft is judged against: the probe and the
// model listing of the vendors the plan uses.
type proposalFactsSource interface {
	menuInputsFor(ctx context.Context, principal string, names []string) []vendor.MenuVendorInput
}

// SetProposalFacts wires the vendor reads of the proposal draft; nil leaves
// the model and effort warnings out.
func (s *TasksService) SetProposalFacts(src proposalFactsSource) { s.proposalFacts = src }

// ProposalDraftResult is a drawn draft and the decisions the card offers.
type ProposalDraftResult struct {
	Draft *ProposalDraftView
	// Offered are the option ids of the card's decision question.
	Offered []string
}

// ProposalAnswerQuery asks for the answer text of one decision.
type ProposalAnswerQuery struct {
	TeamID    string
	RequestID string
	Choice    string
	Note      string
	Edits     *ProposalEdits
}

// ProposalAnswerView is the decision answer to send: the question, the chosen
// option and the text (the edit document for an approval with edits, the note
// for work solo and reject).
type ProposalAnswerView struct {
	QuestionID string
	OptionID   string
	Text       string
}

// proposalContext is a pending proposal read for a draft.
type proposalContext struct {
	view    *TeamView
	base    *teams.DraftBase
	facts   *teams.DraftFacts
	offered []string
}

// ProposalDraft draws the pending proposal of a team with the edits applied.
func (s *TasksService) ProposalDraft(ctx context.Context, principal, teamID, requestID string, edits *ProposalEdits) (ProposalDraftResult, error) {
	pc, err := s.proposalContext(ctx, principal, teamID, requestID)
	if err != nil {
		return ProposalDraftResult{}, err
	}
	draft, err := teams.ViewDraft(pc.base, edits, pc.facts)
	if err != nil {
		return ProposalDraftResult{}, fmt.Errorf("draw the proposal: %w", err)
	}
	return ProposalDraftResult{Draft: draft, Offered: pc.offered}, nil
}

// ProposalAnswer builds and checks the answer text of a decision on the
// pending proposal of a team. The document is the one the card has always
// sent; it is checked against the host's own strict decoder before it leaves.
func (s *TasksService) ProposalAnswer(ctx context.Context, principal string, q *ProposalAnswerQuery) (ProposalAnswerView, error) {
	pc, err := s.proposalContext(ctx, principal, q.TeamID, q.RequestID)
	if err != nil {
		return ProposalAnswerView{}, err
	}
	if !slices.Contains(pc.offered, q.Choice) {
		return ProposalAnswerView{}, errcode.New(errcode.TasksProposalChoiceNotOffered, "the proposal card does not offer this decision")
	}
	out := ProposalAnswerView{QuestionID: proposalDecisionQuestion, OptionID: q.Choice}
	switch q.Choice {
	case decisionApprove:
		err = pc.requireRepos(&ProposalEdits{})
	case decisionApproveEdited:
		out.Text, err = pc.editDocument(q.Edits)
	case decisionSolo, decisionReject:
		if len(q.Note) > MaxProposalNoteBytes {
			return ProposalAnswerView{}, errcode.New(errcode.TasksProposalTooLarge, "the note is over 4 KiB")
		}
		out.Text = q.Note
	}
	return out, err
}

// proposalDecisionQuestion is the id of the card's one question.
const proposalDecisionQuestion = "decision"

// requireRepos refuses an approval while an agent has no repository under a
// root that is not a repository.
func (pc *proposalContext) requireRepos(edits *ProposalEdits) error {
	v, err := teams.ViewDraft(pc.base, edits, pc.facts)
	if err != nil {
		return fmt.Errorf("read the repositories: %w", err)
	}
	if v.RepoBlock != "" {
		return errcode.New(errcode.TasksProposalRepoInvalid, v.RepoBlock)
	}
	return nil
}

func (pc *proposalContext) editDocument(edits *ProposalEdits) (string, error) {
	if edits == nil {
		edits = &ProposalEdits{}
	}
	built, err := teams.BuildProposalEdits(pc.base, edits, pc.facts)
	if err != nil {
		return "", fmt.Errorf("build the edit document: %w", err)
	}
	if built.Problem != nil {
		return "", built.Problem
	}
	if !built.Changed {
		return "", errcode.New(errcode.TasksProposalEditsEmpty, "approve with edits needs at least one edit")
	}
	if err := pc.requireRepos(edits); err != nil {
		return "", err
	}
	if err := teams.VerifyDocument(pc.base, pc.facts, built.Document); err != nil {
		return "", fmt.Errorf("check the edit document: %w", err)
	}
	return built.Document, nil
}

// proposalContext reads the team and its pending card. The request must be
// the card of this team's proposal, which is still waiting for a decision.
func (s *TasksService) proposalContext(ctx context.Context, principal, teamID, requestID string) (*proposalContext, error) {
	if err := authorizeVendor(principal); err != nil {
		return nil, err
	}
	view, err := s.GetTeam(ctx, teamID, "")
	if err != nil {
		return nil, err
	}
	if view.VaultLocked {
		return nil, errcode.New(errcode.VendorVaultLocked, "the vault is locked; the proposal cannot be read")
	}
	offered, ok := s.pendingProposalOffers(teamID, requestID)
	if !ok || view.Summary.State != string(vendorstore.TeamStateProposed) {
		return nil, errcode.New(errcode.TasksProposalNotPending, "the team is not waiting for a decision on this request")
	}
	base := draftBaseOf(&view)
	return &proposalContext{view: &view, base: base, facts: s.draftFacts(ctx, principal, &view), offered: offered}, nil
}

// pendingProposalOffers finds the team's pending card and the options of its
// decision question.
func (s *TasksService) pendingProposalOffers(teamID, requestID string) ([]string, bool) {
	if s.interactions == nil || s.interactions.owner == nil || requestID == "" {
		return nil, false
	}
	for _, ticket := range s.interactions.owner.Pending() {
		if ticket.Binding.InvocationID != teamID || ticket.RequestID != requestID || ticket.Relayed || ticket.Binding.ToolName != teamProposeToolName {
			continue
		}
		return decisionOptionIDs(ticket.Questions), true
	}
	return nil, false
}

func decisionOptionIDs(questions []interaction.Question) []string {
	var ids []string
	for i := range questions {
		if questions[i].ID != proposalDecisionQuestion {
			continue
		}
		for _, o := range questions[i].Options {
			ids = append(ids, o.ID)
		}
	}
	return ids
}

// draftBaseOf maps the team read model onto the proposal the rules edit. The
// ids are plan-local: the team id and its dot are cut.
func draftBaseOf(view *TeamView) *teams.DraftBase {
	prefix := view.Summary.TeamID + "."
	local := func(id string) string { return strings.TrimPrefix(id, prefix) }
	base := &teams.DraftBase{
		Base: view.Base, BaseBranches: view.BaseBranches, RepoRequired: view.RepoRequired, Repos: view.Repos,
	}
	if view.Budget != nil {
		base.Budget = &teams.TeamBudget{MaxAgents: int(view.Budget.MaxAgents), MaxDurationSeconds: view.Budget.MaxDurationSeconds}
	}
	for i := range view.WorkItems {
		base.WorkItems = append(base.WorkItems, view.WorkItems[i].Key)
	}
	for i := range view.Tasks {
		n := &view.Tasks[i]
		t := teams.DraftTask{
			ID: local(n.TaskID), FullID: n.TaskID, ParentID: local(n.ParentTaskID), HierarchyRole: n.HierarchyRole,
			CatalogRole: n.CatalogRole, Vendor: n.Vendor, Model: n.Model, Effort: n.Effort, Goal: n.Goal,
			WriteScope: slices.Clone(n.WriteScope), Repo: n.Repo,
		}
		if n.WorkItem != nil {
			t.WorkItem = n.WorkItem.Key
		}
		base.Tasks = append(base.Tasks, t)
	}
	return base
}

// draftFacts gathers the catalog and the vendors' answers. What cannot be read
// stays unknown, and an unknown is never called wrong.
func (s *TasksService) draftFacts(ctx context.Context, principal string, view *TeamView) *teams.DraftFacts {
	facts := &teams.DraftFacts{CatalogModels: map[string][]string{}, ModelsByVendor: map[string][]string{}}
	if s.workspaces != nil {
		if eff, _, err := s.workspaces.GetEffectiveConfig(ctx, view.Summary.WorkspaceID, nil); err == nil {
			facts.CatalogRoles = make(map[string]struct{}, len(eff.Roles))
			for i := range eff.Roles {
				r := &eff.Roles[i]
				facts.CatalogRoles[r.Name] = struct{}{}
				if r.Model != "" {
					facts.CatalogModels[r.Vendor] = append(facts.CatalogModels[r.Vendor], r.Model)
				}
			}
		}
	}
	if s.proposalFacts == nil {
		return facts
	}
	var names []string
	for i := range view.Tasks {
		if v := view.Tasks[i].Vendor; v != "" && !slices.Contains(names, v) {
			names = append(names, v)
		}
	}
	ctx, cancel := context.WithTimeout(ctx, VendorUnaryLimit)
	defer cancel()
	inputs := s.proposalFacts.menuInputsFor(ctx, principal, names)
	applyVendorAnswers(facts, inputs)
	return facts
}

// applyVendorAnswers records the model lists and effort levels the vendors
// answered. A vendor whose listing failed or is empty has no known list, and
// one whose probe did not succeed has no known effort levels.
func applyVendorAnswers(facts *teams.DraftFacts, inputs []vendor.MenuVendorInput) {
	bases := map[string][]string{}
	listings := map[string]*vendor.Listing{}
	for i := range inputs {
		in := &inputs[i]
		if l := in.Listing; l != nil && l.UnavailableReason == "" && len(l.Models) > 0 {
			for _, m := range l.Models {
				facts.ModelsByVendor[in.Vendor] = append(facts.ModelsByVendor[in.Vendor], m.ID)
			}
		}
		if in.ProbeKnown && in.Outcome == CheckOK {
			bases[in.Vendor], listings[in.Vendor] = vendor.CapabilityEfforts(in.HasEffort, in.EffortLevels), in.Listing
		}
	}
	facts.EffortIDs = func(name, model string) ([]string, bool) {
		base, known := bases[name]
		if !known {
			return nil, false
		}
		return vendor.EffortsForModel(base, listings[name], model), true
	}
}
