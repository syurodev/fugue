package app

// F11.2b amend path: fugue_team_amend changes an active team (§5.4).
// Task budget edits apply at once through TeamAmended and re-sealed specs.
// A role change, a new role, more agents, a team budget, a follow-up limit or
// a work item creates a small inbox card and waits for the user, while the
// team keeps running unchanged.
// The lead's notice is the tool result only: no transcript item and no wake
// (Q-99). Retry of a failed task is not here — it is F11.3 (Q-100).

import (
	"context"
	"encoding/json"
	"strings"
	"time"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
	"github.com/syurodev/fugue/internal/workitems"
)

// teamAmendToolName is the MCP tool name the lead's session calls.
const teamAmendToolName = "fugue_team_amend"

// teamAmendQuestionID is the question ID of the amend card.
const teamAmendQuestionID = "amend"

// teamAmendTaskLimit bounds one amendment's additions (§5.3 bounds).
const teamAmendTaskLimit = 64

// teamAmendPayload is the sealed payload of a TeamAmended append.
type teamAmendPayload struct {
	RoleEdits    []decidedRole     `json:"role_edits,omitempty"`
	AddedTaskIDs []string          `json:"added_task_ids,omitempty"`
	Budget       *teams.TeamBudget `json:"budget,omitempty"`
	// FollowUpLimits raise the follow-up limit of a chain (§5.5), by chain root.
	FollowUpLimits []followUpLimitEdit `json:"follow_up_limits,omitempty"`
	// WorkItems are the team-level items the user-approved amend adds (TH-12).
	WorkItems []string `json:"work_items,omitempty"`
}

// AmendArgs is the fugue_team_amend input after decoding. task_budgets alone
// apply at once; role changes, add_roles, add_tasks and team budget changes
// need the user (OR-E16) and go to a card.
type AmendArgs struct {
	TeamID      string                 `json:"team_id"`
	Roles       []teams.RoleEdit       `json:"roles,omitempty"`
	TaskBudgets []teams.TaskBudgetEdit `json:"task_budgets,omitempty"`
	AddRoles    []teams.ProposedRole   `json:"add_roles,omitempty"`
	AddTasks    []teams.ProposedTask   `json:"add_tasks,omitempty"`
	Budget      *teams.TeamBudget      `json:"budget,omitempty"`
	// FollowUpLimits ask for more follow-ups in a chain than an agent may start
	// alone (§5.5); they wait for the user like a budget change.
	FollowUpLimits []followUpLimitEdit `json:"follow_up_limits,omitempty"`
	// WorkItems names additional items for the team as a whole (TH-12,
	// normalized keys); they link only after the user approves the card.
	WorkItems []string `json:"work_items,omitempty"`
}

// teamAmendInputSchema is the JSON Schema of fugue_team_amend shown to the
// vendor. Bounds mirror the teams input bounds (§5.3).
const teamAmendInputSchema = `{
  "type": "object",
  "properties": {
    "team_id": {"type": "string", "minLength": 1},
    "roles": {
      "type": "array", "maxItems": 24,
      "description": "Changes to roles the team already has, one entry per role. They wait for the user's approval and reach only sessions started afterwards.",
      "items": {
        "type": "object",
        "properties": {
          "name": {"type": "string"},
          "vendor": {"type": "string", "enum": ["claude", "codex", "agy"]},
          "model": {"type": "string", "maxLength": 128},
          "effort": {"type": "string", "enum": ["low", "medium", "high", "xhigh", "max"]},
          "clear_effort": {"type": "boolean", "description": "Back to the vendor default effort (Auto); not together with effort."},
          "permission": {"type": "string", "enum": ["read", "write"], "description": "A role keeps its permission; a different one is refused."}
        },
        "required": ["name"]
      }
    },
    "task_budgets": {
      "type": "array", "maxItems": 64,
      "items": {
        "type": "object",
        "properties": {
          "task_id": {"type": "string"},
          "budget": {
            "type": "object",
            "properties": {
              "max_turns": {"type": "integer", "minimum": 0},
              "max_tokens": {"type": "integer", "minimum": 0},
              "max_duration_seconds": {"type": "integer", "minimum": 0}
            }
          }
        },
        "required": ["task_id", "budget"]
      }
    },
    "add_roles": {
      "type": "array", "maxItems": 24,
      "items": {
        "type": "object",
        "properties": {
          "name": {"type": "string"},
          "vendor": {"type": "string", "enum": ["claude", "codex", "agy"]},
          "model": {"type": "string", "maxLength": 128},
          "effort": {"type": "string", "enum": ["low", "medium", "high", "xhigh", "max"]},
          "permission": {"type": "string", "enum": ["read", "write"]},
          "checks": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["name", "vendor", "permission"]
      }
    },
    "add_tasks": {
      "type": "array", "maxItems": 64,
      "items": {
        "type": "object",
        "properties": {
          "id": {"type": "string"},
          "parent_task_id": {"type": "string"},
          "team_role": {"type": "string", "enum": ["lead", "team_manager", "member", "solo"]},
          "role": {"type": "string"},
          "goal": {"type": "string"},
          "context": {"type": "string"},
          "write_scope": {"type": "array", "items": {"type": "string"}},
          "deliverable": {"type": "string", "enum": ["diff", "report", "both"]},
          "depends_on": {"type": "array", "items": {"type": "string"}},
          "checks": {"type": "array", "items": {"type": "string"}},
          "work_item": {"type": "string", "maxLength": 128, "description": "The work item this new task works, as a Jira key (PROJ-123), a Jira browse URL, or a local item key. At most one per task."},
          "repo": {"type": "string", "maxLength": 256, "description": "The repository this new task works in: a path relative to the workspace root. A child task inherits its parent's."}
        },
        "required": ["id", "team_role", "role", "goal", "write_scope", "deliverable"]
      }
    },
    "follow_up_limits": {
      "type": "array", "maxItems": 64,
      "items": {
        "type": "object",
        "properties": {
          "task_id": {"type": "string"},
          "limit": {"type": "integer", "minimum": 4, "maximum": 16}
        },
        "required": ["task_id", "limit"],
        "additionalProperties": false
      }
    },
    "work_items": {
      "type": "array", "maxItems": 16,
      "items": {"type": "string", "minLength": 1, "maxLength": 128},
      "description": "Additional work items the team works, as Jira keys (PROJ-123), Jira browse URLs, or local item keys. They link only after the user approves the amendment."
    },
    "budget": {
      "type": "object",
      "properties": {
        "max_agents": {"type": "integer", "minimum": 0, "maximum": 64},
        "max_duration_seconds": {"type": "integer", "minimum": 0, "maximum": 604800}
      },
      "additionalProperties": false
    }
  },
  "required": ["team_id"]
}`

// teamAmendTool builds the fugue_team_amend Fugue tool (§5.4). The call
// itself is read-risk and never asks: a task budget edit applies at once, and
// anything else creates the card, which is the ask.
func teamAmendTool(svc *TeamProposalService) *FugueTool {
	return &FugueTool{
		Name:        teamAmendToolName,
		PreApproved: true,
		Description: "Amend a team you lead while it runs. A task's budget changes at once. " +
			"Changing a role's vendor, model or effort, adding a role or agents, or changing " +
			"the team budget, follow-up limits or work items waits for the user on a small " +
			"approval card, and the team keeps running unchanged until they decide. An " +
			"approved role change reaches only sessions started afterwards.",
		InputSchema: json.RawMessage(teamAmendInputSchema),
		Descriptor:  interaction.Descriptor{Risk: interaction.RiskRead, Confirm: interaction.ConfirmNever},
		Available: func(ctx context.Context, info vendorstore.Session) bool {
			enabled, err := svc.teamsEnabled(ctx, info.WorkspaceID)
			if err != nil || !enabled {
				return false
			}
			_, active, activeErr := svc.store.ActiveTeamForSession(ctx, info.ID)
			return activeErr == nil && active
		},
		Plan: func(json.RawMessage) (FugueToolPlan, error) { return FugueToolPlan{}, nil },
		Run: func(ctx context.Context, sessionID string, args json.RawMessage) (string, error) {
			decoded, err := decodeAmendArgs(args)
			if err != nil {
				return "", err
			}
			return svc.Amend(ctx, sessionID, decoded)
		},
	}
}

// decodeAmendArgs decodes the tool arguments strictly. The error text is
// fixed: amendment content never reaches errors (§13).
func decodeAmendArgs(raw json.RawMessage) (*AmendArgs, error) {
	decoder := json.NewDecoder(strings.NewReader(string(raw)))
	decoder.DisallowUnknownFields()
	var args AmendArgs
	if err := decoder.Decode(&args); err != nil {
		return nil, errcode.New(errcode.InvalidArgument, "the amendment arguments do not match the tool schema")
	}
	return &args, nil
}

// Amend applies the session's amendments to one of its active teams (§5.4).
func (s *TeamProposalService) Amend(ctx context.Context, sessionID string, args *AmendArgs) (string, error) {
	if err := validateAmendRequest(args); err != nil {
		return "", err
	}
	unlock := s.locks.lock(sessionID)
	defer unlock()
	eff, snap, err := s.resolveTeamsSession(ctx, sessionID)
	if err != nil {
		return "", err
	}
	if normErr := normalizeTeamWorkItemArgs(&args.WorkItems, args.AddTasks, eff.Workitems.Jira.Sites); normErr != nil {
		return "", normErr
	}
	if repoErr := s.prepareAmendRepos(ctx, &snap, args); repoErr != nil {
		return "", repoErr
	}
	rec, _, err := s.store.TeamSnapshot(ctx, args.TeamID)
	if err != nil {
		return "", boundaryError("read the amended team", err)
	}
	if rec.SessionID != sessionID {
		return "", errcode.New(errcode.NotFound, "the team is not an active team of this session")
	}
	if rec.State != vendorstore.TeamStateActive {
		return "", errcode.New(errcode.FailedPrecondition, "only an active team can be amended")
	}
	decided, err := s.decidedRoles(ctx, rec.TeamID)
	if err != nil {
		return "", err
	}
	return s.routeAmend(ctx, sessionID, &rec, args, decided)
}

// routeAmend applies a task budget edit at once and sends everything else to
// the user: no role change applies without a card.
func (s *TeamProposalService) routeAmend(ctx context.Context, sessionID string, rec *vendorstore.TeamRecord,
	args *AmendArgs, decided []decidedRole,
) (string, error) {
	changes, err := roleChanges(args.Roles, decided)
	if err != nil {
		return "", err
	}
	if len(changes) > 0 || needsCard(args) {
		return s.requestAmendCard(ctx, sessionID, rec, args, decided, changes)
	}
	if len(args.TaskBudgets) == 0 {
		if s.pendingAmends.get(rec.TeamID) != nil {
			return "the amendment changes nothing against the roles in force; an earlier amendment still waits " +
				"for the user, and approving it still applies what its card lists", nil
		}
		return "the amendment changes nothing; the team keeps running unchanged", nil
	}
	return s.applyDirectAmend(ctx, rec, args, decided)
}

func validateAmendRequest(args *AmendArgs) error {
	if args == nil || args.TeamID == "" {
		return errcode.New(errcode.InvalidArgument, "the amendment names a team")
	}
	if len(args.AddTasks) > teamAmendTaskLimit {
		return errcode.New(errcode.InvalidArgument, "an amendment carries at most 64 tasks")
	}
	for i := range args.AddTasks {
		// A task profile would change a role's vendor, model or effort without
		// the card naming it; the tool schema has no such field.
		if args.AddTasks[i].Profile != nil {
			return errcode.New(errcode.InvalidArgument, "an added task carries no profile; change the role instead")
		}
	}
	if err := teams.ValidateTeamBudget(args.Budget); err != nil {
		return errcode.Wrap(errcode.InvalidArgument, "the amendment budget is invalid", err)
	}
	return validateFollowUpLimitEdits(args.FollowUpLimits)
}

// needsCard reports whether anything besides role changes and task budgets
// waits for the user.
func needsCard(args *AmendArgs) bool {
	return len(args.AddRoles) > 0 || len(args.AddTasks) > 0 || args.Budget != nil || len(args.FollowUpLimits) > 0 || len(args.WorkItems) > 0
}

// validateAmendAnswer pre-validates one amend card answer before the card
// resolves, with the same fail-closed rules as the proposal card.
func (s *TeamProposalService) validateAmendAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error {
	option, _, err := decisionAnswerOf(teamAmendQuestionID, decision)
	if err != nil {
		return err
	}
	if option == "" {
		return nil
	}
	if option != decisionApprove && option != decisionReject {
		return errcode.New(errcode.InvalidArgument, "the decision option was not offered")
	}
	if option == decisionReject {
		return nil
	}
	pending := s.pendingAmends.get(ticket.Binding.InvocationID)
	if pending == nil || pending.amendID != ticket.Binding.AttemptID {
		return errcode.New(errcode.FailedPrecondition, "the amendment is no longer pending")
	}
	rec, _, err := s.store.TeamSnapshot(ctx, ticket.Binding.InvocationID)
	if err != nil {
		return boundaryError("read the amended team", err)
	}
	if rec.SessionID != ticket.Binding.SessionID || rec.State != vendorstore.TeamStateActive {
		return errcode.New(errcode.FailedPrecondition, "the amendment is no longer pending")
	}
	_, err = s.checkPendingAmend(ctx, &rec, pending)
	return err
}

// applyAmendAnswer applies one amend card answer. An approved amend really
// creates its queued tasks in the same transaction as the TeamAmended event,
// and nothing starts them (Q-98); a rejected amend changes nothing.
func (s *TeamProposalService) applyAmendAnswer(ctx context.Context, ticket *interaction.Ticket, decision *interaction.Decision) error {
	option, _, err := decisionAnswerOf(teamAmendQuestionID, decision)
	if err != nil {
		return err
	}
	teamID := ticket.Binding.InvocationID
	unlock := s.locks.lock(ticket.Binding.SessionID)
	defer unlock()
	pending := s.pendingAmends.get(teamID)
	if option == "" {
		// A dismissed card no longer waits for anything.
		if pending != nil && pending.amendID == ticket.Binding.AttemptID {
			s.pendingAmends.clear(teamID)
		}
		return nil
	}
	if pending == nil || pending.amendID != ticket.Binding.AttemptID {
		return errcode.New(errcode.FailedPrecondition, "the amendment is no longer pending")
	}
	if option == decisionReject {
		s.pendingAmends.clear(teamID)
		return nil
	}
	return s.approveAmendment(ctx, ticket.Binding.SessionID, teamID, pending)
}

// approveAmendment applies a user-approved amend under the session's keyed
// lock: the additions re-validate against the current team, and the added
// roles, role and budget edits and added tasks all land in the one AmendTeam
// transaction. A session that has ended never applies it (fail closed).
func (s *TeamProposalService) approveAmendment(ctx context.Context, sessionID, teamID string, pending *pendingAmend) error {
	args := pending.args
	eff, _, err := s.resolveTeamsSession(ctx, sessionID)
	if err != nil {
		return err
	}
	rec, _, err := s.store.TeamSnapshot(ctx, teamID)
	if err != nil {
		return boundaryError("read the amended team", err)
	}
	if rec.SessionID != sessionID || rec.State != vendorstore.TeamStateActive {
		return errcode.New(errcode.FailedPrecondition, "the amendment is no longer pending")
	}
	decided, validErr := s.checkPendingAmend(ctx, &rec, pending)
	if validErr != nil {
		return validErr
	}
	added := make([]vendorstore.NewTaskInput, 0, len(args.AddTasks))
	addedIDs := make([]string, 0, len(args.AddTasks))
	for i := range args.AddTasks {
		taskInput, inputErr := newTaskInputOf(teamID, &args.AddTasks[i], s.ids)
		if inputErr != nil {
			return inputErr
		}
		added = append(added, *taskInput)
		addedIDs = append(addedIDs, taskInput.TaskID)
	}
	edits, err := s.planProfileEdits(ctx, &rec, args, decided, eff.Roles, addedIDs...)
	if err != nil {
		return err
	}
	edits.payload, err = s.amendPayloadWithWorkItems(edits.payload, args)
	if err != nil {
		return err
	}
	if _, amendErr := s.store.AmendTeam(ctx, teamID, &vendorstore.TeamAmendInput{
		ExpectedSeq: rec.LastSeq, AmendEventID: edits.eventID, AmendPayload: edits.payload,
		ResealedSpecs: edits.reseals, AddedTasks: added,
	}); amendErr != nil {
		return boundaryError("apply the amendment", amendErr)
	}
	s.applyAmendWorkItemLinks(ctx, &rec, args)
	s.rearmTeamDeadlineOnAmend(ctx, teamID, args.Budget)
	s.pendingAmends.clear(teamID)
	return nil
}

// amendPayloadWithWorkItems records the TH-12 team-level items an approved
// amend adds in the sealed payload, so the decided baseline stays readable.
func (s *TeamProposalService) amendPayloadWithWorkItems(raw []byte, args *AmendArgs) ([]byte, error) {
	if len(args.WorkItems) == 0 {
		return raw, nil
	}
	var payload teamAmendPayload
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "decode the amendment payload", err)
	}
	payload.WorkItems = args.WorkItems
	out, err := json.Marshal(payload)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "marshal the amendment payload", err)
	}
	return out, nil
}

// applyAmendWorkItemLinks applies the TH-12 links of a user-approved amend
// after the TeamAmended transaction committed: team-level items with
// source=team_proposal, the added tasks' items with source=team_task.
// Best-effort, like every post-decision effect.
func (s *TeamProposalService) applyAmendWorkItemLinks(ctx context.Context, rec *vendorstore.TeamRecord, args *AmendArgs) {
	if s.items == nil || rec == nil {
		return
	}
	for _, key := range args.WorkItems {
		s.items.linkTeamItem(ctx, rec.WorkspaceID, rec.TeamID, key, workitems.LinkSourceTeamProposal)
	}
	for _, key := range amendTaskWorkItems(args.AddTasks) {
		s.items.linkTeamItem(ctx, rec.WorkspaceID, rec.TeamID, key, workitems.LinkSourceTeamTask)
	}
}

func (s *TeamProposalService) rearmTeamDeadlineOnAmend(ctx context.Context, teamID string, budget *teams.TeamBudget) {
	if budget == nil || budget.MaxDurationSeconds <= 0 {
		return
	}
	deadlineMs := s.now().Add(time.Duration(budget.MaxDurationSeconds) * time.Second).UnixMilli()
	if err := s.store.ArmTeamTimer(ctx, &vendorstore.TeamTimerArmInput{
		TeamID: teamID, Kind: vendorstore.TimerKindTeamDeadline, DeadlineMs: deadlineMs,
	}); err == nil && s.onTimerArmed != nil {
		s.onTimerArmed()
	}
}
