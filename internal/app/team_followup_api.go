package app

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
)

// FollowUpTaskCommand carries one FollowUpTask call (host-api §5.3, v0.30).
type FollowUpTaskCommand struct {
	CommandID   string
	TeamID      string
	TaskID      string
	Message     string
	WriteScope  []string
	Deliverable string
}

// FollowUpTaskResult is the new task and the path it took.
type FollowUpTaskResult struct {
	Task        TaskNodeView
	Mode        string
	FreshReason string
}

// followUpState serializes user follow-ups and remembers their command_ids;
// the maps are guarded by the service's dedupMu.
type followUpState struct {
	mu    sync.Mutex
	dedup map[string]followUpDedupEntry
	order []string
}

type followUpDedupEntry struct {
	result      FollowUpTaskResult
	fingerprint string
}

// FollowUpTask starts the follow-up of a done task for the local user with
// command_id deduplication: the same command_id never creates a second task.
// The user is not bound by the agent limits but the follow-up is counted
// (orchestration §5.5). It fails closed while the vault is locked.
func (s *TasksService) FollowUpTask(ctx context.Context, cmd *FollowUpTaskCommand) (FollowUpTaskResult, error) {
	if err := validateFollowUpCommand(cmd); err != nil {
		return FollowUpTaskResult{}, err
	}
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return FollowUpTaskResult{}, errcode.New(errcode.Unavailable, "the vault is locked; follow-up is unavailable")
	}
	if s.teamTasks == nil {
		return FollowUpTaskResult{}, errcode.New(errcode.Unavailable, "team follow-up service is unavailable")
	}
	// One user follow-up at a time: the dedup check and the insert are one
	// critical section, so two calls with one command_id make one task.
	s.followUp.mu.Lock()
	defer s.followUp.mu.Unlock()
	fp := followUpFingerprint(cmd)
	if cached, known, conflict := s.lookupFollowUpDedup(cmd.CommandID, fp); conflict {
		return FollowUpTaskResult{}, errcode.New(errcode.InvalidArgument, "command_id was already used for a different command")
	} else if known {
		return cached, nil
	}
	out, err := s.teamTasks.FollowUpByUser(ctx, cmd.TeamID, cmd.TaskID, cmd.Message, cmd.WriteScope, cmd.Deliverable)
	if err != nil {
		return FollowUpTaskResult{}, err
	}
	node, err := s.readRecoveredTaskNode(ctx, cmd.TeamID, out.TaskID)
	if err != nil {
		return FollowUpTaskResult{}, err
	}
	res := FollowUpTaskResult{Task: node, Mode: out.Mode, FreshReason: out.FreshReason}
	s.rememberFollowUpDedup(cmd.CommandID, fp, &res)
	return res, nil
}

func validateFollowUpCommand(cmd *FollowUpTaskCommand) error {
	if cmd == nil || cmd.CommandID == "" {
		return errcode.New(errcode.InvalidArgument, "command_id is required")
	}
	if cmd.TeamID == "" {
		return errcode.New(errcode.TasksTeamNotFound, "team_id is required")
	}
	if cmd.TaskID == "" {
		return errcode.New(errcode.TasksTaskNotFound, "task_id is required")
	}
	if strings.TrimSpace(cmd.Message) == "" || len(cmd.Message) > maxFollowUpMessageBytes {
		return errcode.New(errcode.InvalidArgument, "message must be 1..4096 bytes")
	}
	return nil
}

func followUpFingerprint(cmd *FollowUpTaskCommand) string {
	h := sha256.New()
	var lenBuf [20]byte
	parts := slices.Concat([]string{cmd.TeamID, cmd.TaskID, strings.TrimSpace(cmd.Message), cmd.Deliverable, strconv.Itoa(len(cmd.WriteScope))}, cmd.WriteScope)
	for _, part := range parts {
		_, _ = h.Write(strconv.AppendInt(lenBuf[:0], int64(len(part)), 10))
		_, _ = h.Write([]byte(":"))
		_, _ = h.Write([]byte(part))
		_, _ = h.Write([]byte("\n"))
	}
	return hex.EncodeToString(h.Sum(nil))
}

func (s *TasksService) lookupFollowUpDedup(commandID, fp string) (FollowUpTaskResult, bool, bool) {
	s.dedupMu.Lock()
	defer s.dedupMu.Unlock()
	entry, ok := s.followUp.dedup[commandID]
	if !ok {
		return FollowUpTaskResult{}, false, false
	}
	if entry.fingerprint != fp {
		return FollowUpTaskResult{}, true, true
	}
	return entry.result, true, false
}

func (s *TasksService) rememberFollowUpDedup(commandID, fp string, res *FollowUpTaskResult) {
	s.dedupMu.Lock()
	defer s.dedupMu.Unlock()
	if s.followUp.dedup == nil {
		s.followUp.dedup = make(map[string]followUpDedupEntry, 16)
	}
	if _, ok := s.followUp.dedup[commandID]; !ok {
		s.followUp.order = append(s.followUp.order, commandID)
		for len(s.followUp.order) > tasksDedupCapacity {
			oldest := s.followUp.order[0]
			s.followUp.order = s.followUp.order[1:]
			delete(s.followUp.dedup, oldest)
		}
	}
	s.followUp.dedup[commandID] = followUpDedupEntry{result: *res, fingerprint: fp}
}
