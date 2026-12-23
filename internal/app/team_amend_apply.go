package app

// The apply side of fugue_team_amend (§5.4): a task budget edit lands at
// once, and an approved card lands through the same plan. Role and budget edits
// are validated against the roles in force (OR-E13) and written in one
// TeamAmended transaction with the re-sealed specs of the tasks they change.

import (
	"context"
	"encoding/json"
	"slices"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workspace"
)

// applyDirectAmend applies a task budget amendment, the only kind that does
// not wait for the user.
func (s *TeamProposalService) applyDirectAmend(ctx context.Context, rec *vendorstore.TeamRecord, args *AmendArgs, decided []decidedRole) (string, error) {
	// A direct amendment adds no role, so it reads no catalog.
	edits, err := s.planProfileEdits(ctx, rec, args, decided, nil)
	if err != nil {
		return "", err
	}
	if _, err := s.store.AmendTeam(ctx, rec.TeamID, &vendorstore.TeamAmendInput{
		ExpectedSeq: rec.LastSeq, AmendEventID: edits.eventID, AmendPayload: edits.payload, ResealedSpecs: edits.reseals,
	}); err != nil {
		return "", boundaryError("apply the amendment", err)
	}
	return "the amendment is applied; the team keeps running with the changed budgets", nil
}

// profileEdits is the validated, ready-to-append form of an amendment's role
// profile and budget edits.
type profileEdits struct {
	eventID string
	payload []byte
	reseals []vendorstore.ResealedTaskSpec
}

// planProfileEdits validates the role and budget edits of an amendment
// against the decided plan (OR-E13) and builds the sealed payload and the
// re-sealed specs. Roles the same amendment adds are recorded in the payload
// too, so the baseline of the next amend sees them; one named like a catalog
// role keeps that role's cross review, which no amendment can set. addedTaskIDs
// rides along for the card path.
func (s *TeamProposalService) planProfileEdits(ctx context.Context, rec *vendorstore.TeamRecord, args *AmendArgs, decided []decidedRole, catalog []workspace.RoleConfig, addedTaskIDs ...string) (*profileEdits, error) {
	changes, err := roleChanges(args.Roles, decided)
	if err != nil {
		return nil, err
	}
	if budgetErr := s.validateBudgetEdits(ctx, args.TaskBudgets, rec); budgetErr != nil {
		return nil, budgetErr
	}
	reseals, err := s.amendedSpecs(ctx, rec, changes, args.TaskBudgets)
	if err != nil {
		return nil, err
	}
	roleEdits := make([]decidedRole, 0, len(changes)+len(args.AddRoles))
	for i := range changes {
		roleEdits = append(roleEdits, changes[i].to)
	}
	for i := range args.AddRoles {
		r := &args.AddRoles[i]
		roleEdits = append(roleEdits, decidedRole{
			Name: r.Name, Vendor: string(r.Vendor), Model: r.Model, Effort: string(r.Effort), Permission: string(r.Permission),
			CrossReview: catalogCrossReview(catalog, r.Name),
		})
	}
	limits, err := s.followUpLimitsOf(ctx, rec, args)
	if err != nil {
		return nil, err
	}
	payload, err := json.Marshal(teamAmendPayload{RoleEdits: roleEdits, AddedTaskIDs: addedTaskIDs, Budget: args.Budget, FollowUpLimits: limits})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal the amendment payload", err)
	}
	eventID, err := s.ids.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "generate the amend event ID", err)
	}
	return &profileEdits{eventID: eventID, payload: payload, reseals: reseals}, nil
}

// catalogCrossReview reports whether the workspace catalog cross-reviews name.
func catalogCrossReview(catalog []workspace.RoleConfig, name string) bool {
	return slices.ContainsFunc(catalog, func(r workspace.RoleConfig) bool { return r.Name == name && r.CrossReview })
}

// followUpLimitsOf names the follow-up limits of an amendment by chain root.
func (s *TeamProposalService) followUpLimitsOf(ctx context.Context, rec *vendorstore.TeamRecord, args *AmendArgs) ([]followUpLimitEdit, error) {
	if len(args.FollowUpLimits) == 0 {
		return nil, nil
	}
	tasks, err := s.teamTasks(ctx, rec.TeamID)
	if err != nil {
		return nil, err
	}
	return normalizeFollowUpLimits(args.FollowUpLimits, tasks)
}

// validateBudgetEdits checks the budget edits name team tasks and carry
// non-negative values.
func (s *TeamProposalService) validateBudgetEdits(ctx context.Context, edits []teams.TaskBudgetEdit, rec *vendorstore.TeamRecord) error {
	tasks := make(map[string]struct{}, rec.TaskCount)
	for i := range edits {
		e := &edits[i]
		if e.TaskID == "" {
			return errcode.New(errcode.InvalidArgument, "the budget edit names a task")
		}
		tasks[e.TaskID] = struct{}{}
		if err := teams.ValidateBudget(&e.Budget); err != nil {
			return errcode.Wrap(errcode.CodeOf(err), "the budget edit does not apply", err)
		}
	}
	if len(tasks) == 0 {
		return nil
	}
	teamTasks, err := s.teamTasks(ctx, rec.TeamID)
	if err != nil {
		return err
	}
	known := make(map[string]struct{}, len(teamTasks))
	for i := range teamTasks {
		known[teamTasks[i].TaskID] = struct{}{}
	}
	for id := range tasks {
		if _, ok := known[id]; !ok {
			return errcode.New(errcode.NotFound, "the budget edit names a task the team does not have")
		}
	}
	return nil
}

// amendedSpecs reads the sealed spec of every task an amendment changes and
// returns its re-sealed content: the edited role profile and budget are part
// of the sealed spec (OR-E13).
func (s *TeamProposalService) amendedSpecs(ctx context.Context, rec *vendorstore.TeamRecord,
	changes []roleChange, budgets []teams.TaskBudgetEdit,
) ([]vendorstore.ResealedTaskSpec, error) {
	if len(changes) == 0 && len(budgets) == 0 {
		return nil, nil
	}
	teamTasks, err := s.teamTasks(ctx, rec.TeamID)
	if err != nil {
		return nil, err
	}
	budgetByTask := make(map[string]teams.TaskBudget, len(budgets))
	for i := range budgets {
		budgetByTask[budgets[i].TaskID] = budgets[i].Budget
	}
	out := make([]vendorstore.ResealedTaskSpec, 0, len(teamTasks))
	for i := range teamTasks {
		t := &teamTasks[i]
		at := slices.IndexFunc(changes, func(c roleChange) bool { return c.to.Name == t.CatalogRole })
		budget, budgetEdited := budgetByTask[t.TaskID]
		if at < 0 && !budgetEdited {
			continue
		}
		var change *roleChange
		if at >= 0 {
			change = &changes[at]
		}
		specJSON, specErr := s.amendedTaskSpec(ctx, rec.TeamID, t.TaskID, change, budget, budgetEdited)
		if specErr != nil {
			return nil, specErr
		}
		out = append(out, vendorstore.ResealedTaskSpec{TaskID: t.TaskID, ProtectedSpec: specJSON})
	}
	return out, nil
}

// amendedTaskSpec re-seals one changed task's spec with its amended profile
// and budget (OR-E13: the decided model is part of the sealed spec).
func (s *TeamProposalService) amendedTaskSpec(ctx context.Context, teamID, taskID string,
	change *roleChange, budget teams.TaskBudget, budgetEdited bool,
) ([]byte, error) {
	spec, err := s.openTaskContent(ctx, teamID, taskID)
	if err != nil {
		return nil, err
	}
	if change != nil {
		spec.Profile = change.profileOver(spec.Profile)
	}
	if budgetEdited {
		b := budget
		spec.Budget = &b
	}
	specJSON, marshalErr := json.Marshal(spec)
	if marshalErr != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal the amended task spec", marshalErr)
	}
	return specJSON, nil
}

// openTaskContent decrypts one task's sealed spec content.
func (s *TeamProposalService) openTaskContent(ctx context.Context, teamID, taskID string) (*teams.ProtectedTaskContent, error) {
	raw, err := s.store.OpenTaskSpec(ctx, teamID, taskID)
	if err != nil {
		return nil, boundaryError("open the sealed task spec", err)
	}
	var content teams.ProtectedTaskContent
	if unmarshalErr := json.Unmarshal(raw, &content); unmarshalErr != nil {
		return nil, errcode.New(errcode.FailedPrecondition, "the sealed task spec is not readable")
	}
	return &content, nil
}

// teamTasks reads a team's task rows.
func (s *TeamProposalService) teamTasks(ctx context.Context, teamID string) ([]vendorstore.TaskRecord, error) {
	_, tasks, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		return nil, boundaryError("read the team's tasks", err)
	}
	return tasks, nil
}

// decidedRoles reads the role profiles in force for the team.
func (s *TeamProposalService) decidedRoles(ctx context.Context, teamID string) ([]decidedRole, error) {
	roles, started, err := rolesInForce(ctx, s.store, teamID)
	if err != nil {
		return nil, err
	}
	if !started {
		return nil, errcode.New(errcode.FailedPrecondition, "the decided plan is not readable")
	}
	return roles, nil
}

// rolesInForce reads the role profiles in force: the sealed TeamStarted roles
// with every TeamAmended payload's role edits applied in sequence order
// (OR-E13), so an amend, a task start and the read API all see what the user
// approved last, not the original approval. started is false while the team
// has no decision.
func rolesInForce(ctx context.Context, store *vendorstore.Store, teamID string) (roles []decidedRole, started bool, err error) {
	_, events, err := store.OpenDecidedPlan(ctx, teamID, "")
	if err != nil {
		return nil, false, boundaryError("open the decided plan", err)
	}
	return foldRoles(events)
}

// foldRoles applies the amendments over the decided plan.
func foldRoles(events []vendorstore.TeamDecisionEvent) (roles []decidedRole, started bool, err error) {
	for i := range events {
		raw := events[i].Payload
		if events[i].Type == vendorstore.EventTeamStarted {
			decision, found, decodeErr := decodeDecision(raw)
			if decodeErr != nil || !found {
				return nil, false, decodeErr
			}
			roles, started = decision.Roles, true
			continue
		}
		var amend teamAmendPayload
		if unmarshalErr := json.Unmarshal(raw, &amend); unmarshalErr != nil || !started {
			return nil, false, errcode.New(errcode.FailedPrecondition, "the amendment is not readable")
		}
		roles = mergeRoleEdits(roles, amend.RoleEdits)
	}
	return roles, started, nil
}

// mergeRoleEdits applies amended role profiles over the baseline by name: a
// known role is replaced, a role an approved amend added is appended. The
// cross-review flag cannot be edited, so a replaced role keeps the decided one.
func mergeRoleEdits(base, edits []decidedRole) []decidedRole {
	out := slices.Clone(base)
	for i := range edits {
		at := slices.IndexFunc(out, func(r decidedRole) bool { return r.Name == edits[i].Name })
		if at < 0 {
			out = append(out, edits[i])
			continue
		}
		role := edits[i]
		role.CrossReview = out[at].CrossReview
		out[at] = role
	}
	return out
}
