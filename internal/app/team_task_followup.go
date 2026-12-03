package app

// Follow-up of a done team task (orchestration §5.5, FUG-171): the delegator,
// or the user, calls the agent of a done child task back to amend its work.
// The call answers at once with the new task and the path it takes: the same
// agent resumed in its worktree, or a fresh agent that receives the old result.

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/teams"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxFollowUpMessageBytes bounds the message of a follow-up (4 KiB).
	maxFollowUpMessageBytes = maxTaskSendBytes
	// defaultFollowUpChainLimit is the follow-ups an agent may start in one
	// chain without a user-approved amend (§5.5, §11).
	defaultFollowUpChainLimit = 3
	// maxFollowUpChainLimit caps the limit an amend may set for a chain.
	maxFollowUpChainLimit = 16
	followUpStateLine     = "user follow-up"
)

// Fixed codes of why a follow-up runs a fresh agent instead of resuming the
// old one (§5.5). They are stored with the task and shown by the client; no
// text of a vendor or of the filesystem is part of them.
const (
	freshNoHandle       = "no_handle"
	freshVendorCannot   = "vendor_cannot"
	freshStopUnproved   = "stop_unproved"
	freshSessionActive  = "session_active"
	freshAccountGone    = "account_unavailable"
	freshWorktreeMiss   = "worktree_missing"
	freshWorktreeDirty  = "worktree_dirty"
	followUpMsgField    = "message"
	followUpFreshPrefix = "a fresh agent runs because "
)

// freshReasonText maps a fresh code to the sentence the tool result carries.
func freshReasonText(code string) string {
	switch code {
	case freshNoHandle:
		return "the vendor never reported a session id for the old agent"
	case freshVendorCannot:
		return "this vendor cannot resume a session"
	case freshStopUnproved:
		return "the old agent's process is not proven stopped"
	case freshSessionActive:
		return "the old agent's session is still active"
	case freshAccountGone:
		return "the account of the old agent is no longer enabled"
	case freshWorktreeMiss:
		return "the old worktree no longer exists"
	case freshWorktreeDirty:
		return "the old worktree has uncommitted changes"
	default:
		return "the old agent cannot be resumed"
	}
}

// followUpRequest is one follow-up call after the transport has identified
// the caller: an agent session, or the local user.
type followUpRequest struct {
	teamID       string
	oldTaskID    string
	by           string
	message      string
	writeScope   []string
	hasScope     bool
	deliverable  vendorstore.TeamDeliverable
	callerSessID string
}

// FollowUpOutcome is the immediate answer of a follow-up.
type FollowUpOutcome struct {
	TaskID      string
	Mode        string
	FreshReason string
}

type followUpArgs struct {
	TaskID      string   `json:"task_id"`
	Message     string   `json:"message"`
	WriteScope  []string `json:"write_scope"`
	Deliverable string   `json:"deliverable"`
}

// FollowUp is the fugue_task_followup tool: the delegator of a done direct
// child task starts its follow-up (§5.5).
func (s *teamTaskService) FollowUp(ctx context.Context, sessionID string, a *followUpArgs) (string, error) {
	out, err := s.followUp(ctx, &followUpRequest{
		oldTaskID: a.TaskID, by: vendorstore.FollowUpByAgent, message: a.Message,
		writeScope: a.WriteScope, hasScope: a.WriteScope != nil,
		deliverable: vendorstore.TeamDeliverable(a.Deliverable), callerSessID: sessionID,
	})
	if err != nil {
		return "", err
	}
	return followUpToolResult(&out)
}

func followUpToolResult(out *FollowUpOutcome) (string, error) {
	res := struct {
		TaskID      string `json:"task_id"`
		Mode        string `json:"follow_up_mode"`
		FreshReason string `json:"fresh_reason,omitempty"`
		Note        string `json:"note"`
	}{TaskID: out.TaskID, Mode: out.Mode, FreshReason: out.FreshReason}
	if out.Mode == vendorstore.FollowUpResumed {
		res.Note = "the same agent resumes in its worktree on a new branch; you will receive its result like any child task"
	} else {
		res.Note = followUpFreshPrefix + freshReasonText(out.FreshReason) + "; the new agent receives a summary and read access to the old result"
	}
	raw, err := json.Marshal(res)
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "encode follow-up result", err)
	}
	return string(raw), nil
}

// FollowUpByUser starts the follow-up the local user asked for (host-api
// FollowUpTask): not limited by the agent limits, but counted.
func (s *teamTaskService) FollowUpByUser(ctx context.Context, teamID, taskID, message string, writeScope []string, deliverable string) (FollowUpOutcome, error) {
	return s.followUp(ctx, &followUpRequest{
		teamID: teamID, oldTaskID: taskID, by: vendorstore.FollowUpByUser, message: message,
		writeScope: writeScope, hasScope: writeScope != nil,
		deliverable: vendorstore.TeamDeliverable(deliverable),
	})
}

func (s *teamTaskService) followUp(ctx context.Context, req *followUpRequest) (FollowUpOutcome, error) {
	msg, err := validateDigestMessage(followUpMsgField, req.message)
	if err != nil {
		return FollowUpOutcome{}, err
	}
	req.message = msg
	if err := validateFollowUpScope(req); err != nil {
		return FollowUpOutcome{}, err
	}
	for attempt := range maxAppendRetries {
		out, followErr := s.followUpOnce(ctx, req)
		if followErr == nil {
			return out, nil
		}
		if errors.Is(followErr, vendorstore.ErrSequenceConflict) && attempt+1 < maxAppendRetries {
			continue
		}
		return FollowUpOutcome{}, followUpError(followErr)
	}
	return FollowUpOutcome{}, errcode.New(errcode.FailedPrecondition, "team event sequence conflict")
}

func validateFollowUpScope(req *followUpRequest) error {
	if req.deliverable != "" && req.deliverable != vendorstore.DeliverableDiff &&
		req.deliverable != vendorstore.DeliverableReport && req.deliverable != vendorstore.DeliverableBoth {
		return errcode.New(errcode.InvalidArgument, "deliverable must be diff, report, or both")
	}
	if len(req.writeScope) > 64 {
		return errcode.New(errcode.InvalidArgument, "write_scope holds at most 64 entries")
	}
	for _, entry := range req.writeScope {
		if strings.TrimSpace(entry) == "" || len(entry) > 512 {
			return errcode.New(errcode.InvalidArgument, "write_scope entries must be 1..512 bytes")
		}
	}
	return nil
}

// followUpError turns a store refusal into the typed error of the call.
func followUpError(err error) error {
	switch {
	case errors.Is(err, vendorstore.ErrFollowUpLimitReached):
		return errcode.New(errcode.FailedPrecondition, "follow-up limit of this chain reached; only the user can raise it through fugue_team_amend (follow_up_limits)")
	case errors.Is(err, vendorstore.ErrTeamAgentCapReached):
		return errcode.New(errcode.FailedPrecondition, "team agent cap reached; only the delegator may raise capacity via fugue_team_amend")
	case errors.Is(err, vendorstore.ErrTaskNotDone):
		return errcode.New(errcode.TasksTaskNotDone, "the team task is not done and cannot be followed up")
	case errors.Is(err, vendorstore.ErrTeamTerminal):
		return errcode.New(errcode.TasksTeamEnded, "the team has ended")
	case errors.Is(err, vendorstore.ErrTaskNotFound):
		return errcode.New(errcode.TasksTaskNotFound, "the team task does not exist in this team")
	case errors.Is(err, vendorstore.ErrTeamTransition):
		return errcode.New(errcode.FailedPrecondition, "the team cannot take a follow-up in its current state")
	case errors.Is(err, vendorstore.ErrTeamInvalidInput):
		return errcode.New(errcode.InvalidArgument, "the follow-up does not satisfy the task rules")
	}
	return boundaryError("start the follow-up", err)
}

// followUpContext is what one attempt resolved before it writes: the team,
// the done task and, for an agent, the delegator.
type followUpContext struct {
	team   vendorstore.TeamRecord
	tasks  []vendorstore.TaskRecord
	target *vendorstore.TaskRecord
	// delegator is the task that receives the new task's result: the direct
	// delegator of the old task, resolved to its latest attempt.
	delegatorID string
	caller      *callerTeamContext
}

func (s *teamTaskService) followUpOnce(ctx context.Context, req *followUpRequest) (FollowUpOutcome, error) {
	fc, err := s.resolveFollowUp(ctx, req)
	if err != nil {
		return FollowUpOutcome{}, err
	}
	spec, err := s.followUpSpec(ctx, fc, req)
	if err != nil {
		return FollowUpOutcome{}, err
	}
	mode, reason, wtPath := s.decideFollowUpMode(ctx, fc)
	in, err := s.followUpInput(ctx, fc, req, spec, mode, reason, wtPath)
	if err != nil {
		return FollowUpOutcome{}, err
	}
	res, err := s.store.FollowUpTask(ctx, fc.team.TeamID, in)
	if err != nil {
		// Not classified here: followUp maps the store sentinels with errors.Is.
		return FollowUpOutcome{}, fmt.Errorf("follow up task %s: %w", fc.target.TaskID, err)
	}
	s.dispatchAfterChange(ctx, fc.team.TeamID)
	if s.wake != nil {
		s.wake.Notify()
	}
	return FollowUpOutcome{TaskID: res.NewTask.TaskID, Mode: mode, FreshReason: reason}, nil
}

// resolveFollowUp authorizes the caller and finds the done task. An agent
// must be the delegator of the task (§6.6, lead takeover included) and the
// team must be active; the user may also follow up in final_review.
func (s *teamTaskService) resolveFollowUp(ctx context.Context, req *followUpRequest) (*followUpContext, error) {
	if req.by == vendorstore.FollowUpByAgent {
		return s.resolveAgentFollowUp(ctx, req)
	}
	return s.resolveUserFollowUp(ctx, req)
}

func (s *teamTaskService) resolveAgentFollowUp(ctx context.Context, req *followUpRequest) (*followUpContext, error) {
	c, err := s.resolveCaller(ctx, req.callerSessID)
	if err != nil {
		return nil, err
	}
	target, err := c.requireDelegator(req.oldTaskID)
	if err != nil {
		return nil, err
	}
	if err = requireDoneForFollowUp(target); err != nil {
		return nil, err
	}
	req.teamID = c.team.TeamID
	return &followUpContext{
		team: c.team, tasks: c.tasks, target: target, caller: c,
		delegatorID: resolvedParentID(target.ParentTaskID, c.tasks),
	}, nil
}

func (s *teamTaskService) resolveUserFollowUp(ctx context.Context, req *followUpRequest) (*followUpContext, error) {
	rec, tasks, err := s.store.TeamSnapshot(ctx, req.teamID)
	if err != nil {
		if errors.Is(err, vendorstore.ErrTeamNotFound) {
			return nil, errcode.New(errcode.TasksTeamNotFound, "the team does not exist")
		}
		return nil, boundaryError("read the team", err)
	}
	if err = requireTeamOpenForFollowUp(rec.State); err != nil {
		return nil, err
	}
	target, ok := findTask(tasks, req.oldTaskID)
	if !ok {
		return nil, errcode.New(errcode.TasksTaskNotFound, "the team task does not exist in this team")
	}
	if err = requireDoneForFollowUp(target); err != nil {
		return nil, err
	}
	return &followUpContext{
		team: rec, tasks: tasks, target: target,
		delegatorID: resolvedParentID(target.ParentTaskID, tasks),
	}, nil
}

// requireTeamOpenForFollowUp lets the user follow up while the team is active
// or awaits its final review.
func requireTeamOpenForFollowUp(state vendorstore.TeamState) error {
	switch state {
	case vendorstore.TeamStateActive, vendorstore.TeamStateFinalReview:
		return nil
	case vendorstore.TeamStateDone, vendorstore.TeamStateCancelled, vendorstore.TeamStateFailed:
		return errcode.New(errcode.TasksTeamEnded, "the team has ended")
	case vendorstore.TeamStateProposed:
	}
	return errcode.New(errcode.FailedPrecondition, "the team is not active")
}

// requireDoneForFollowUp refuses every state but done, pointing the delegator
// to the tool that does fit the state (§5.5).
func requireDoneForFollowUp(target *vendorstore.TaskRecord) error {
	switch target.State {
	case vendorstore.TaskStateDone:
		if target.HierarchyRole != vendorstore.RoleMember && target.HierarchyRole != vendorstore.RoleTeamManager {
			return errcode.New(errcode.InvalidArgument, "only a member or team manager task can be followed up")
		}
		return nil
	case vendorstore.TaskStateReview:
		return errcode.New(errcode.TasksTaskNotDone, "the task is in review; use fugue_task_reject to request changes")
	case vendorstore.TaskStateFailed:
		return errcode.New(errcode.TasksTaskNotDone, "the task failed; use fugue_task_retry")
	case vendorstore.TaskStateStopped, vendorstore.TaskStateCancelled:
		return errcode.New(errcode.TasksTaskNotDone, "the task was stopped or cancelled and cannot be followed up")
	case vendorstore.TaskStateQueued, vendorstore.TaskStateStarting, vendorstore.TaskStateRunning,
		vendorstore.TaskStateAsking, vendorstore.TaskStateChecking, vendorstore.TaskStateIntegrating,
		vendorstore.TaskStateUnknown:
	}
	return errcode.New(errcode.TasksTaskNotDone, "the task is not done yet")
}

// followUpSpec builds the sealed spec of the new task from the old one: the
// same goal, checks and profile; the scope and deliverable the caller asked
// for; and the follow-up fields. The new scope of a team manager's call must
// stay inside the scope that manager was given.
func (s *teamTaskService) followUpSpec(ctx context.Context, fc *followUpContext, req *followUpRequest) ([]byte, error) {
	raw, err := s.store.OpenTaskSpec(ctx, fc.team.TeamID, fc.target.TaskID)
	if err != nil {
		return nil, boundaryError("open the task spec", err)
	}
	var spec teams.ProtectedTaskContent
	if err = json.Unmarshal(raw, &spec); err != nil {
		return nil, errcode.Wrap(errcode.Internal, "decode the task spec", err)
	}
	if req.hasScope {
		if err = s.requireScopeWithinCaller(ctx, fc, req.writeScope); err != nil {
			return nil, err
		}
		spec.WriteScope = append([]string{}, req.writeScope...)
	}
	spec.FollowUpOf, spec.FollowUpBy, spec.FollowUpMessage = fc.target.TaskID, req.by, req.message
	out, err := json.Marshal(spec)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode the follow-up spec", err)
	}
	return out, nil
}

// requireScopeWithinCaller checks that a new write_scope stays inside the
// scope the calling team manager was given. A lead delegates within the whole
// workspace and the user is not bound by a scope.
func (s *teamTaskService) requireScopeWithinCaller(ctx context.Context, fc *followUpContext, scope []string) error {
	if fc.caller == nil || fc.caller.role != vendorstore.RoleTeamManager || len(scope) == 0 {
		return nil
	}
	raw, err := s.store.OpenTaskSpec(ctx, fc.team.TeamID, fc.caller.caller.TaskID)
	if err != nil {
		return boundaryError("open the caller task spec", err)
	}
	var callerSpec teams.ProtectedTaskContent
	if err = json.Unmarshal(raw, &callerSpec); err != nil {
		return errcode.Wrap(errcode.Internal, "decode the caller task spec", err)
	}
	for _, entry := range scope {
		if !scopeEntryCovered(entry, callerSpec.WriteScope) {
			return errcode.New(errcode.PermissionDenied, "write_scope is outside the scope you were given")
		}
	}
	return nil
}

// scopeEntryCovered reports whether a scope entry is the same pattern as one
// of the allowed entries or is matched by one of them. It is conservative: an
// entry it cannot show to be inside the allowed scope is refused.
func scopeEntryCovered(entry string, allowed []string) bool {
	norm := normalizeScopePath(entry)
	for _, a := range allowed {
		if norm == normalizeScopePath(a) || matchWriteScopePattern(norm, a) {
			return true
		}
	}
	return false
}

// followUpInput assembles the store input: the limits an agent is bound by,
// the revision decision of a final_review, and the mailbox lines.
func (s *teamTaskService) followUpInput(
	ctx context.Context, fc *followUpContext, req *followUpRequest,
	spec []byte, mode, reason, wtPath string,
) (*vendorstore.FollowUpInput, error) {
	createdID, err := s.ids.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "generate the follow-up event ID", err)
	}
	in := &vendorstore.FollowUpInput{
		ExpectedSeq: fc.team.LastSeq, OldTaskID: fc.target.TaskID, CreatedEventID: createdID,
		By: req.by, Mode: mode, Reason: reason, WorktreePath: wtPath,
		ProtectedSpec: spec, Deliverable: req.deliverable,
	}
	leadID := leadTaskIDOf(fc.tasks)
	if req.by == vendorstore.FollowUpByAgent {
		in.ChainLimit = s.followUpChainLimit(ctx, &fc.team, fc.tasks, fc.target.TaskID)
		in.MaxTeamAgents = resolveTeamAgentCap(ctx, s.store, s.teamsCfg, &fc.team)
		return in, nil
	}
	if fc.team.State == vendorstore.TeamStateFinalReview {
		rev, revErr := s.finalReviewRevision(fc, req.message, leadID)
		if revErr != nil {
			return nil, revErr
		}
		in.Revision = rev
	}
	// The delegator reads one line: the lead of a final_review already gets
	// the message as the revision reason, so it is not told twice.
	if fc.delegatorID != "" && (fc.team.State != vendorstore.TeamStateFinalReview || fc.delegatorID != leadID) {
		item, mailErr := json.Marshal(mailboxDigestItem{TaskID: fc.target.TaskID, State: followUpStateLine, Summary: req.message})
		if mailErr != nil {
			return nil, errcode.Wrap(errcode.Internal, "encode the follow-up mailbox line", mailErr)
		}
		in.Mailbox = []vendorstore.MailboxEnqueueInput{{
			RecipientTaskID: fc.delegatorID, Kind: vendorstore.MailboxKindDigest, Payload: item, Informational: true,
		}}
	}
	return in, nil
}

// finalReviewRevision is the TeamDecided(revision) a user's follow-up appends
// first when the team awaits its final review: the reason is the message, and
// the lead gets the single digest of it (§5.5).
func (s *teamTaskService) finalReviewRevision(fc *followUpContext, message, leadID string) (*vendorstore.AppendTeamEventInput, error) {
	payload, err := json.Marshal(struct {
		Reason string `json:"reason"`
	}{Reason: message})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode final review revision", err)
	}
	evID, err := s.ids.NewID()
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "generate final review revision event ID", err)
	}
	return &vendorstore.AppendTeamEventInput{
		EventID: evID, EventType: vendorstore.EventTeamDecided, Outcome: "revision", ProtectedPayload: payload,
		Mailbox: digestSummaryRows(fc.team.TeamID, leadID, "final_review_rejected", "", message, false),
	}, nil
}
