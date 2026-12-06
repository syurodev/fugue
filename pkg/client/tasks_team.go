package client

import (
	"context"
	"fmt"
	"time"

	"connectrpc.com/connect"

	tasksv1 "github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/tasks/v1/tasksv1connect"
)

// TeamSummary is the metadata-only summary of one team (host-api v0.19 §5.3,
// INV-09). It is returned even while the vault is locked.
type TeamSummary struct {
	TeamID        string
	WorkspaceID   string
	SessionID     string
	State         string
	WaitingReason string
	TaskCount     uint32
	RunningCount  uint32
	AskingCount   uint32
	FailedCount   uint32
	LastSeq       int64
	CreatedAt     time.Time
	UpdatedAt     time.Time
	EndedAt       time.Time
}

// TeamBudget carries optional team-wide §11 limits.
type TeamBudget struct {
	MaxAgents          uint32
	MaxDurationSeconds int64
}

// TaskNode is one node in a team's task tree (§5.3). When the team view is
// returned with VaultLocked=true, Goal and WriteScope are empty.
type TaskNode struct {
	TaskID         string
	ParentTaskID   string
	RetryOf        string
	FollowUpOf     string
	FollowUpMode   string
	FollowUpReason string
	Attempt        uint32
	HierarchyRole  string
	CatalogRole    string
	Vendor         string
	Model          string
	AccountID      string
	State          string
	FailureCode    string
	SessionID      string
	Goal           string
	WriteScope     []string
	DependsOn      []string
	LastChannelSeq int64
	ElapsedMs      int64
}

// TeamView is the full read model of one team (§5.3).
type TeamView struct {
	Summary          TeamSummary
	VaultLocked      bool
	Title            string
	Brief            string
	Budget           *TeamBudget
	PendingRequestID string
	Tasks            []TaskNode
	DiffText         string
	DiffTruncated    bool
}

// ListTeamsInput carries optional filters for ListTeams.
type ListTeamsInput struct {
	WorkspaceID string
	SessionID   string
}

// GetTeamInput carries one GetTeam request. DiffTaskID may be a task ID or
// "@team" for the team branch final-review diff.
type GetTeamInput struct {
	TeamID     string
	DiffTaskID string
}

// RecoverTaskInput carries one RecoverTask request for a task in state
// unknown (decision: resume, keep_diff, or cancel).
type RecoverTaskInput struct {
	CommandID string
	TeamID    string
	TaskID    string
	Decision  string
	Reason    string
}

// FollowUpTaskInput carries one FollowUpTask request for a done task.
type FollowUpTaskInput struct {
	CommandID   string
	TeamID      string
	TaskID      string
	Message     string
	WriteScope  []string
	Deliverable string
}

// FollowUpTaskResult is the new task and the path it took (resumed or fresh).
type FollowUpTaskResult struct {
	Task        TaskNode
	Mode        string
	FreshReason string
}

// FollowUpTask starts a local user's follow-up of a done task with command_id
// deduplication (§5.3).
func (c *Client) FollowUpTask(ctx context.Context, in *FollowUpTaskInput) (FollowUpTaskResult, error) {
	req := &tasksv1.FollowUpTaskRequest{}
	if in != nil {
		req.CommandId = in.CommandID
		req.TeamId = in.TeamID
		req.TaskId = in.TaskID
		req.Message = in.Message
		req.WriteScope = in.WriteScope
		req.Deliverable = in.Deliverable
	}
	res, err := tasksv1connect.NewTaskServiceClient(c.hc, c.base).FollowUpTask(ctx, connect.NewRequest(req))
	if err != nil {
		return FollowUpTaskResult{}, fmt.Errorf("follow up task: %w", err)
	}
	return FollowUpTaskResult{
		Task: taskNodeFromProto(res.Msg.GetTask()), Mode: res.Msg.GetFollowUpMode(), FreshReason: res.Msg.GetFreshReason(),
	}, nil
}

// ListTeams returns metadata-only team summaries (§5.3). Succeeds while the
// vault is locked.
func (c *Client) ListTeams(ctx context.Context, in *ListTeamsInput) ([]TeamSummary, error) {
	req := &tasksv1.ListTeamsRequest{}
	if in != nil {
		req.WorkspaceId = in.WorkspaceID
		req.SessionId = in.SessionID
	}
	res, err := tasksv1connect.NewTaskServiceClient(c.hc, c.base).ListTeams(ctx, connect.NewRequest(req))
	if err != nil {
		return nil, fmt.Errorf("list teams: %w", err)
	}
	out := make([]TeamSummary, 0, len(res.Msg.GetTeams()))
	for _, t := range res.Msg.GetTeams() {
		out = append(out, teamSummaryFromProto(t))
	}
	return out, nil
}

// GetTeam returns the read model for one team (§5.3).
func (c *Client) GetTeam(ctx context.Context, in *GetTeamInput) (TeamView, error) {
	req := &tasksv1.GetTeamRequest{}
	if in != nil {
		req.TeamId = in.TeamID
		req.DiffTaskId = in.DiffTaskID
	}
	res, err := tasksv1connect.NewTaskServiceClient(c.hc, c.base).GetTeam(ctx, connect.NewRequest(req))
	if err != nil {
		return TeamView{}, fmt.Errorf("get team: %w", err)
	}
	return teamViewFromProto(res.Msg.GetTeam()), nil
}

// RecoverTask applies a local user's recovery decision (resume, keep_diff, or
// cancel) to an unknown task with command_id deduplication (§5.3).
func (c *Client) RecoverTask(ctx context.Context, in *RecoverTaskInput) (TaskNode, error) {
	req := &tasksv1.RecoverTaskRequest{}
	if in != nil {
		req.CommandId = in.CommandID
		req.TeamId = in.TeamID
		req.TaskId = in.TaskID
		req.Decision = in.Decision
		req.Reason = in.Reason
	}
	res, err := tasksv1connect.NewTaskServiceClient(c.hc, c.base).RecoverTask(ctx, connect.NewRequest(req))
	if err != nil {
		return TaskNode{}, fmt.Errorf("recover task: %w", err)
	}
	return taskNodeFromProto(res.Msg.GetTask()), nil
}

// TaskControlInput carries one StopTask or RestartTask request; the two RPCs
// share the wire shape. ExpectedRevision is the team revision the caller last
// read (TeamSummary.LastSeq).
type TaskControlInput struct {
	CommandID        string
	TeamID           string
	TaskID           string
	ExpectedRevision int64
	Reason           string
}

func (in *TaskControlInput) wireFields() (commandID, teamID, taskID string, expectedRevision int64, reason string) {
	if in == nil {
		return "", "", "", 0, ""
	}
	return in.CommandID, in.TeamID, in.TaskID, in.ExpectedRevision, in.Reason
}

// taskNodeCall dials one TaskService RPC that answers with a TaskNode; nodeOf
// reads the answer's task.
func taskNodeCall[Req, Resp any](
	c *Client, ctx context.Context, req *Req, what string, nodeOf func(*Resp) *tasksv1.TaskNode,
	call func(tasksv1connect.TaskServiceClient, context.Context, *connect.Request[Req]) (*connect.Response[Resp], error),
) (TaskNode, error) {
	res, err := call(tasksv1connect.NewTaskServiceClient(c.hc, c.base), ctx, connect.NewRequest(req))
	if err != nil {
		return TaskNode{}, fmt.Errorf("%s: %w", what, err)
	}
	return taskNodeFromProto(nodeOf(res.Msg)), nil
}

// StopTask stops one active task for the local user with command_id
// deduplication and CAS on the team revision; the worktree and diff are kept
// (§5.3).
func (c *Client) StopTask(ctx context.Context, in *TaskControlInput) (TaskNode, error) {
	req := &tasksv1.StopTaskRequest{}
	req.CommandId, req.TeamId, req.TaskId, req.ExpectedRevision, req.Reason = in.wireFields()
	return taskNodeCall(c, ctx, req, "stop task", (*tasksv1.StopTaskResponse).GetTask, tasksv1connect.TaskServiceClient.StopTask)
}

// RestartTask restarts one stopped or failed task for the local user as a
// fresh queued attempt, with command_id deduplication and CAS on the team
// revision (§5.3).
func (c *Client) RestartTask(ctx context.Context, in *TaskControlInput) (TaskNode, error) {
	req := &tasksv1.RestartTaskRequest{}
	req.CommandId, req.TeamId, req.TaskId, req.ExpectedRevision, req.Reason = in.wireFields()
	return taskNodeCall(c, ctx, req, "restart task", (*tasksv1.RestartTaskResponse).GetTask, tasksv1connect.TaskServiceClient.RestartTask)
}

func teamSummaryFromProto(s *tasksv1.TeamSummary) TeamSummary {
	out := TeamSummary{
		TeamID:        s.GetTeamId(),
		WorkspaceID:   s.GetWorkspaceId(),
		SessionID:     s.GetSessionId(),
		State:         s.GetState(),
		WaitingReason: s.GetWaitingReason(),
		TaskCount:     s.GetTaskCount(),
		RunningCount:  s.GetRunningCount(),
		AskingCount:   s.GetAskingCount(),
		FailedCount:   s.GetFailedCount(),
		LastSeq:       s.GetLastSeq(),
	}
	if s.GetCreatedAt() != nil {
		out.CreatedAt = s.GetCreatedAt().AsTime()
	}
	if s.GetUpdatedAt() != nil {
		out.UpdatedAt = s.GetUpdatedAt().AsTime()
	}
	if s.GetEndedAt() != nil {
		out.EndedAt = s.GetEndedAt().AsTime()
	}
	return out
}

func teamViewFromProto(v *tasksv1.TeamView) TeamView {
	out := TeamView{
		Summary:          teamSummaryFromProto(v.GetSummary()),
		VaultLocked:      v.GetVaultLocked(),
		Title:            v.GetTitle(),
		Brief:            v.GetBrief(),
		PendingRequestID: v.GetPendingRequestId(),
		Tasks:            make([]TaskNode, 0, len(v.GetTasks())),
		DiffText:         v.GetDiffText(),
		DiffTruncated:    v.GetDiffTruncated(),
	}
	if b := v.GetBudget(); b != nil {
		out.Budget = &TeamBudget{
			MaxAgents:          b.GetMaxAgents(),
			MaxDurationSeconds: b.GetMaxDurationSeconds(),
		}
	}
	for _, t := range v.GetTasks() {
		out.Tasks = append(out.Tasks, taskNodeFromProto(t))
	}
	return out
}

func taskNodeFromProto(t *tasksv1.TaskNode) TaskNode {
	return TaskNode{
		TaskID:         t.GetTaskId(),
		ParentTaskID:   t.GetParentTaskId(),
		RetryOf:        t.GetRetryOf(),
		FollowUpOf:     t.GetFollowUpOf(),
		FollowUpMode:   t.GetFollowUpMode(),
		FollowUpReason: t.GetFollowUpReason(),
		Attempt:        t.GetAttempt(),
		HierarchyRole:  t.GetHierarchyRole(),
		CatalogRole:    t.GetCatalogRole(),
		Vendor:         t.GetVendor(),
		Model:          t.GetModel(),
		AccountID:      t.GetAccountId(),
		State:          t.GetState(),
		FailureCode:    t.GetFailureCode(),
		SessionID:      t.GetSessionId(),
		Goal:           t.GetGoal(),
		WriteScope:     append([]string(nil), t.GetWriteScope()...),
		DependsOn:      append([]string(nil), t.GetDependsOn()...),
		LastChannelSeq: t.GetLastChannelSeq(),
		ElapsedMs:      t.GetElapsedMs(),
	}
}
