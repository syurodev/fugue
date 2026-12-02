package app

// FUG-164 tool-call feed lines: when a team task's session records a tool
// call, the team event log gets a TaskToolCalled event whose channel line feeds
// the team events view. The sealed payload carries only the normalized tool
// name — never arguments, paths or output — and a task stops recording lines
// at maxToolLinesPerTask, so a chatty task cannot flood the log.

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// maxToolLinesPerTask bounds the tool_call lines one task adds to the log.
const maxToolLinesPerTask = 200

// taskToolCallPayload is the sealed payload of TaskToolCalled.
type taskToolCallPayload struct {
	Tool string `json:"tool"`
}

// toolLineAttempts bounds the appends of one tool call: a concurrent append to
// the same team moves its sequence, so the line retries on a conflict.
const toolLineAttempts = 3

// maxTrackedToolTasks bounds the per-task line counters; the counters are only
// a flood guard, so hitting the bound resets them rather than growing forever.
const maxTrackedToolTasks = 1024

// ObserveToolCall appends the tool_call feed line of one recorded tool call of
// sessionID. It runs off the transcript writer's path, so a failed append only
// costs the line. Sessions outside a team, tasks that already ended, locked
// vaults, names that are not plain identifiers and tasks past the cap record
// nothing. A line only counts against the task's budget once it is appended.
func (s *teamTaskService) ObserveToolCall(ctx context.Context, sessionID, tool string) {
	name, _, ok := normalizeToolName(tool)
	if !ok || s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return
	}
	task, found, err := s.store.TaskForSession(ctx, sessionID)
	if err != nil || !found {
		return
	}
	if isTerminalTaskState(task.State) {
		s.dropToolLines(task.TaskID)
		return
	}
	if !s.toolLineAvailable(task.TaskID) {
		return
	}
	payload, err := json.Marshal(taskToolCallPayload{Tool: name})
	if err != nil {
		return
	}
	evID, idErr := s.ids.NewID()
	if idErr != nil {
		return
	}
	if s.appendToolLine(ctx, &task, evID, payload) {
		s.countToolLine(task.TaskID)
	}
}

// appendToolLine appends the event, re-reading the team sequence when a
// concurrent append won the race.
func (s *teamTaskService) appendToolLine(ctx context.Context, task *vendorstore.TaskRecord, eventID string, payload []byte) bool {
	var err error
	for range toolLineAttempts {
		_, err = s.store.AppendTeamEvent(ctx, task.TeamID, s.teamSeq(ctx, task.TeamID), &vendorstore.AppendTeamEventInput{
			EventID: eventID, TaskID: task.TaskID, EventType: vendorstore.EventTaskToolCalled, ProtectedPayload: payload,
		})
		if err == nil {
			return true
		}
		if !errors.Is(err, vendorstore.ErrSequenceConflict) {
			break
		}
	}
	slog.DebugContext(ctx, "recording the tool call line failed", "team_id", task.TeamID, "task_id", task.TaskID, "error_code", string(errcode.CodeOf(err)))
	return false
}

func isTerminalTaskState(state vendorstore.TaskState) bool {
	switch state {
	case vendorstore.TaskStateDone, vendorstore.TaskStateFailed, vendorstore.TaskStateStopped, vendorstore.TaskStateCancelled:
		return true
	case vendorstore.TaskStateQueued, vendorstore.TaskStateStarting, vendorstore.TaskStateRunning, vendorstore.TaskStateAsking,
		vendorstore.TaskStateChecking, vendorstore.TaskStateReview, vendorstore.TaskStateIntegrating, vendorstore.TaskStateUnknown:
		return false
	default:
		return false
	}
}

// toolLineAvailable reports whether the task still has line budget.
func (s *teamTaskService) toolLineAvailable(taskID string) bool {
	s.toolLineMu.Lock()
	defer s.toolLineMu.Unlock()
	return s.toolLines[taskID] < maxToolLinesPerTask
}

// countToolLine spends one line of the task's budget after a successful append.
func (s *teamTaskService) countToolLine(taskID string) {
	s.toolLineMu.Lock()
	defer s.toolLineMu.Unlock()
	if s.toolLines == nil || len(s.toolLines) >= maxTrackedToolTasks {
		s.toolLines = make(map[string]int)
	}
	s.toolLines[taskID]++
}

// dropToolLines forgets the counter of an ended task.
func (s *teamTaskService) dropToolLines(taskID string) {
	s.toolLineMu.Lock()
	defer s.toolLineMu.Unlock()
	delete(s.toolLines, taskID)
}

// toolCallObserver adapts ObserveToolCall to the transcript writer: it hands
// each call to a supervised task, and reads the team service when it runs
// because the team services are wired after the transcripts.
func (hp *HostProcess) toolCallObserver() ToolCallObserver {
	return func(_ context.Context, session, tool string) {
		hp.rt.goTask("team.tool-line", func(lineCtx context.Context) error {
			if hp.rt.teamTasks != nil {
				hp.rt.teamTasks.ObserveToolCall(lineCtx, session, tool)
			}
			return nil
		})
	}
}
