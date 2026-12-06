package app

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strconv"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

const (
	// maxControlReasonBytes caps the optional user reason of a StopTask or
	// RestartTask command; it travels in the event's sealed payload.
	maxControlReasonBytes = 512
	// stopFailureCode marks a task that the local user's stop command ended.
	stopFailureCode = "stopped_by_user"
)

// TaskControlCommand carries one StopTask or RestartTask call (host-api
// §5.3); the two requests share the wire shape, so the service shares one
// command type.
type TaskControlCommand struct {
	CommandID        string
	TeamID           string
	TaskID           string
	ExpectedRevision int64
	Reason           string
}

// taskControlApply applies one control to the team task service and names the
// task to read back (the stopped task, or the fresh attempt).
type taskControlApply = func(t *teamTaskService, ctx context.Context, teamID, taskID string, expectedRevision int64, reason string) (string, error)

// taskControlState serializes one control RPC and remembers its command_ids;
// the dedup check and the write are one critical section, so two calls with
// one command_id make one mutation.
type taskControlState struct {
	mu    sync.Mutex
	dedup map[string]controlDedupEntry
	order []string
}

type controlDedupEntry struct {
	node        TaskNodeView
	fingerprint string
}

// StopTask stops one active task for the local user with command_id
// deduplication (host-api §5.3). The task ends as stopped with its worktree
// and diff kept. expected_revision is the team revision the caller last read
// (TeamSummary.last_seq); a stale revision fails with tasks.revision_conflict
// and the typed detail names the current one. It fails closed while the vault
// is locked.
func (s *TasksService) StopTask(ctx context.Context, cmd *TaskControlCommand) (TaskNodeView, error) {
	return s.runTaskControl(ctx, &s.stopControls, cmd, (*teamTaskService).StopByUser)
}

// RestartTask restarts one stopped or failed task for the local user with
// command_id deduplication (host-api §5.3): the source is superseded and a
// fresh attempt is queued through the team scheduler. expected_revision and
// the vault gate behave as in StopTask.
func (s *TasksService) RestartTask(ctx context.Context, cmd *TaskControlCommand) (TaskNodeView, error) {
	return s.runTaskControl(ctx, &s.restartControls, cmd, (*teamTaskService).RestartByUser)
}

// validateTaskControl checks the shared stop/restart command shape (§5.3).
func validateTaskControl(cmd *TaskControlCommand) error {
	if cmd == nil || cmd.CommandID == "" {
		return errcode.New(errcode.InvalidArgument, "command_id is required")
	}
	if cmd.TeamID == "" {
		return errcode.New(errcode.TasksTeamNotFound, "team_id is required")
	}
	if cmd.TaskID == "" {
		return errcode.New(errcode.TasksTaskNotFound, "task_id is required")
	}
	if cmd.ExpectedRevision < 1 {
		return errcode.New(errcode.InvalidArgument, "expected_revision must be the team revision the caller last read")
	}
	return nil
}

// runTaskControl validates one user control command, deduplicates it by
// command_id, applies it, and reads back the task the application named.
func (s *TasksService) runTaskControl(ctx context.Context, st *taskControlState, cmd *TaskControlCommand, apply taskControlApply) (TaskNodeView, error) {
	if err := validateTaskControl(cmd); err != nil {
		return TaskNodeView{}, err
	}
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return TaskNodeView{}, errcode.New(errcode.Unavailable, "the vault is locked; team task controls are unavailable")
	}
	if s.teamTasks == nil {
		return TaskNodeView{}, errcode.New(errcode.Unavailable, "team task controls are unavailable")
	}
	st.mu.Lock()
	defer st.mu.Unlock()
	fp := controlFingerprint(cmd.TeamID, cmd.TaskID, cmd.Reason)
	if cached, known, conflict := s.lookupControlDedup(st, cmd.CommandID, fp); conflict {
		return TaskNodeView{}, errcode.New(errcode.InvalidArgument, "command_id was already used for a different command")
	} else if known {
		return cached, nil
	}
	readID, err := apply(s.teamTasks, ctx, cmd.TeamID, cmd.TaskID, cmd.ExpectedRevision, cmd.Reason)
	if err != nil {
		return TaskNodeView{}, err
	}
	node, err := s.readRecoveredTaskNode(ctx, cmd.TeamID, readID)
	if err != nil {
		return TaskNodeView{}, err
	}
	s.rememberControlDedup(st, cmd.CommandID, fp, &node)
	return node, nil
}

// controlFingerprint fingerprints the meaning of one control command; the
// expected revision is left out on purpose, so a caller that reloads and
// retries with the same command_id replays instead of conflicting.
func controlFingerprint(teamID, taskID, reason string) string {
	h := sha256.New()
	var lenBuf [20]byte
	for _, part := range []string{teamID, taskID, strings.TrimSpace(reason)} {
		_, _ = h.Write(strconv.AppendInt(lenBuf[:0], int64(len(part)), 10))
		_, _ = h.Write([]byte(":"))
		_, _ = h.Write([]byte(part))
		_, _ = h.Write([]byte("\n"))
	}
	return hex.EncodeToString(h.Sum(nil))
}

func (s *TasksService) lookupControlDedup(st *taskControlState, commandID, fp string) (TaskNodeView, bool, bool) {
	entry, ok := st.dedup[commandID]
	if !ok {
		return TaskNodeView{}, false, false
	}
	if entry.fingerprint != fp {
		return TaskNodeView{}, true, true
	}
	return entry.node, true, false
}

func (s *TasksService) rememberControlDedup(st *taskControlState, commandID, fp string, node *TaskNodeView) {
	if st.dedup == nil {
		st.dedup = make(map[string]controlDedupEntry, 16)
	}
	if _, ok := st.dedup[commandID]; !ok {
		st.order = append(st.order, commandID)
		for len(st.order) > tasksDedupCapacity {
			oldest := st.order[0]
			st.order = st.order[1:]
			delete(st.dedup, oldest)
		}
	}
	st.dedup[commandID] = controlDedupEntry{node: *node, fingerprint: fp}
}

// controlReasonPayload seals the optional user reason into the event payload.
func controlReasonPayload(reason string) ([]byte, error) {
	cutReason, _ := truncateUTF8(strings.TrimSpace(reason), maxControlReasonBytes)
	payload, err := json.Marshal(struct {
		Reason string `json:"reason,omitempty"`
	}{Reason: cutReason})
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "encode control reason", err)
	}
	return payload, nil
}

// revisionConflict builds the typed stale-revision refusal; the Connect error
// detail carries the team's current revision.
func revisionConflict(current int64) error {
	return errcode.Wrap(errcode.TasksRevisionConflict, "the team changed since you read it; reload and retry", currentRevisionError{current: current})
}

// currentRevisionError names the team revision the host has now; hostapi
// copies it into the typed error detail.
type currentRevisionError struct {
	current int64
}

func (e currentRevisionError) Error() string {
	return "the team revision is now " + strconv.FormatInt(e.current, 10)
}

func (e currentRevisionError) CurrentRevision() uint64 {
	if e.current < 0 {
		return 0
	}
	return uint64(e.current)
}
