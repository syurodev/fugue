package app

// FUG-164 tool-call feed lines: when a team task's session records a tool
// call, the team event log gets a TaskToolCalled event whose channel line feeds
// the team events view. The sealed payload carries only the normalized tool
// name — never arguments, paths or output — and a task stops recording lines
// at maxToolLinesPerTask, so a chatty task cannot flood the log.

import (
	"context"
	"encoding/json"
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

// ObserveToolCall appends the tool_call feed line of one recorded tool call of
// sessionID. It runs off the transcript writer's path, so a failed append only
// costs the line. Sessions outside a team, locked vaults, names that are not
// plain identifiers and tasks past the cap record nothing.
func (s *teamTaskService) ObserveToolCall(ctx context.Context, sessionID, tool string) {
	name, _, ok := normalizeToolName(tool)
	if !ok || s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return
	}
	task, found, err := s.store.TaskForSession(ctx, sessionID)
	if err != nil || !found || !s.takeToolLine(task.TaskID) {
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
	if _, err := s.store.AppendTeamEvent(ctx, task.TeamID, s.teamSeq(ctx, task.TeamID), &vendorstore.AppendTeamEventInput{
		EventID: evID, TaskID: task.TaskID, EventType: vendorstore.EventTaskToolCalled, ProtectedPayload: payload,
	}); err != nil {
		slog.DebugContext(ctx, "recording the tool call line failed", "team_id", task.TeamID, "task_id", task.TaskID, "error_code", string(errcode.CodeOf(err)))
	}
}

// takeToolLine reserves one tool_call line of the task's budget; the count is
// per process, so a restart grants a fresh budget.
func (s *teamTaskService) takeToolLine(taskID string) bool {
	s.toolLineMu.Lock()
	defer s.toolLineMu.Unlock()
	if s.toolLines == nil {
		s.toolLines = make(map[string]int)
	}
	if s.toolLines[taskID] >= maxToolLinesPerTask {
		return false
	}
	s.toolLines[taskID]++
	return true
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
