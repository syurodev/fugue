package vendorstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/sealing"
	"github.com/syurodev/fugue/internal/vault"
)

// MaxTaskRetries bounds how many automatic/delegator retries a task may run
// without user approval via fugue_team_amend (Q-126, OR-E16).
const MaxTaskRetries = 2

// MaxManualRestarts bounds explicit local-user restarts of one root chain
// (FUG-28): generous next to MaxTaskRetries, which only caps the automatic
// paths, with the safety ceiling keeping a runaway client from growing the
// chain forever.
const MaxManualRestarts = 16

// maxQuotaReassignRetries bounds automatic quota-exhaustion reassignments per
// task so repeated quota failures across accounts cannot loop indefinitely.
const maxQuotaReassignRetries = 6

// TaskRetryInput describes one atomic retry of a failed task (Q-126).
type TaskRetryInput struct {
	ExpectedSeq       int64
	SupersededEventID string
	CreatedEventID    string
	SupersededPayload []byte
	// MaxTeamAgents, when positive, enforces the §11 non-lead task ceiling
	// (including retry attempts) inside the retry transaction.
	MaxTeamAgents int
	// QuotaReassign bypasses MaxTaskRetries for automatic quota-exhaustion
	// reassignment across accounts (orchestration §8, budget §3).
	QuotaReassign bool
	// UserRestart marks an explicit local-user restart (FUG-28): the cap is
	// MaxManualRestarts, not MaxTaskRetries, so a user can restart after the
	// automatic retries were exhausted.
	UserRestart bool
}

// TaskRetryResult returns the newly created queued retry attempt and new team sequence.
type TaskRetryResult struct {
	NewTask TaskRecord
	LastSeq int64
}

type retrySourceRow struct {
	parentTaskID string
	role         TeamRole
	catalogRole  string
	deliverable  TeamDeliverable
	dependsJSON  string
	depth        int
	state        TaskState
	specEnv      []byte
	attempt      int
	followUpOf   string
	followUpBy   string
}

// RetryTask atomically supersedes a failed task (failed -> stopped via
// TaskSuperseded) and inserts the next attempt (<root>~r<n>, queued) with the
// identical sealed spec in one SQLite transaction (Q-126). It backs the
// automatic retry paths; the Host API user path is RestartTask.
func (s *Store) RetryTask(ctx context.Context, teamID, taskID string, in *TaskRetryInput) (TaskRetryResult, error) {
	return s.retryTaskSource(ctx, teamID, taskID, in, false)
}

// RestartTask atomically supersedes a stopped or failed task (both land in
// stopped via TaskSuperseded) and inserts the next attempt (<root>~r<n>,
// queued) with the identical sealed spec in one SQLite transaction (FUG-28).
// It is the local user's restart path; the attempt cap and one-retry-child
// rule of RetryTask apply unchanged.
func (s *Store) RestartTask(ctx context.Context, teamID, taskID string, in *TaskRetryInput) (TaskRetryResult, error) {
	return s.retryTaskSource(ctx, teamID, taskID, in, true)
}

func (s *Store) retryTaskSource(ctx context.Context, teamID, taskID string, in *TaskRetryInput, allowStopped bool) (TaskRetryResult, error) {
	if in == nil || teamID == "" || taskID == "" || in.ExpectedSeq < 1 ||
		in.SupersededEventID == "" || in.CreatedEventID == "" {
		return TaskRetryResult{}, fmt.Errorf("%w: team_id, task_id, event IDs and positive expected_seq are required", ErrTeamInvalidInput)
	}
	snap, err := s.requireUnlockedVault()
	if err != nil {
		return TaskRetryResult{}, err
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return TaskRetryResult{}, fmt.Errorf("begin retry task tx: %w", err)
	}
	defer rollback(ctx, tx)

	res, err := s.executeRetryTx(ctx, tx, teamID, taskID, in, allowStopped)
	if err != nil {
		return TaskRetryResult{}, err
	}
	if err := s.commitTeamTx(ctx, teamID, res.LastSeq, snap, true, tx.Commit); err != nil {
		return TaskRetryResult{}, err
	}
	return res, nil
}

func (s *Store) executeRetryTx(ctx context.Context, tx *sql.Tx, teamID, taskID string, in *TaskRetryInput, allowStopped bool) (TaskRetryResult, error) {
	meta, err := loadTeamMetaForUpdate(ctx, tx, teamID, in.ExpectedSeq)
	if err != nil {
		return TaskRetryResult{}, err
	}
	if isTeamTerminal(meta.State) {
		return TaskRetryResult{}, fmt.Errorf("%w: retry on terminal team %s", ErrTeamTerminal, teamID)
	}
	if meta.State != TeamStateActive {
		return TaskRetryResult{}, fmt.Errorf("%w: team %s is not active", ErrTeamTransition, teamID)
	}
	src, err := loadRetrySource(ctx, tx, teamID, taskID, allowStopped)
	if err != nil {
		return TaskRetryResult{}, err
	}
	retryCap := MaxTaskRetries
	if in.QuotaReassign {
		retryCap = maxQuotaReassignRetries
	}
	if in.UserRestart {
		retryCap = MaxManualRestarts
	}
	if src.attempt >= 1+retryCap {
		return TaskRetryResult{}, ErrRetryLimitReached
	}
	if in.MaxTeamAgents > 0 {
		var nonLead int
		if qErr := tx.QueryRowContext(ctx,
			`SELECT COUNT(*) FROM team_tasks WHERE team_id = ? AND hierarchy_role NOT IN ('lead', 'solo')`,
			teamID,
		).Scan(&nonLead); qErr != nil {
			return TaskRetryResult{}, fmt.Errorf("count team non-lead tasks: %w", qErr)
		}
		if nonLead >= in.MaxTeamAgents {
			return TaskRetryResult{}, fmt.Errorf("%w: %d >= %d", ErrTeamAgentCapReached, nonLead, in.MaxTeamAgents)
		}
	}
	rootID, err := resolveRetryRoot(ctx, tx, teamID, taskID)
	if err != nil {
		return TaskRetryResult{}, err
	}
	newID := fmt.Sprintf("%s~r%d", rootID, src.attempt)
	now := s.clock.Now().UnixMilli()
	return s.commitRetryRows(ctx, tx, teamID, taskID, newID, meta, &src, in, now)
}

func (s *Store) commitRetryRows(
	ctx context.Context,
	tx *sql.Tx,
	teamID, oldTaskID, newTaskID string,
	meta teamMetaRow,
	src *retrySourceRow,
	in *TaskRetryInput,
	now int64,
) (TaskRetryResult, error) {
	rawKey, err := s.unwrapTeamKey(teamID, meta.KeyID, meta.WrappedKey)
	if err != nil {
		return TaskRetryResult{}, err
	}
	defer clear(rawKey)

	specBytes, err := sealing.OpenPayload(teamSpecRecordType, teamID, oldTaskID, "spec", meta.KeyID, rawKey, src.specEnv)
	if err != nil {
		return TaskRetryResult{}, fmt.Errorf("open superseded task spec: %w", err)
	}
	seq1 := meta.LastSeq + 1
	supEv := &AppendTeamEventInput{
		EventID: in.SupersededEventID, TaskID: oldTaskID, EventType: EventTaskSuperseded,
		ProtectedPayload: in.SupersededPayload,
	}
	if writeErr := s.writeAppendedEvent(ctx, tx, teamID, seq1, supEv, meta, now); writeErr != nil {
		return TaskRetryResult{}, writeErr
	}
	seq2 := seq1 + 1
	rec, err := s.insertRetriedTask(ctx, tx, teamID, oldTaskID, newTaskID, seq2, meta.KeyID, rawKey, specBytes, src, in.CreatedEventID, now)
	if err != nil {
		return TaskRetryResult{}, err
	}
	if err := bumpTeamAfterInsert(ctx, tx, teamID, seq2, 1, now); err != nil {
		return TaskRetryResult{}, err
	}
	return TaskRetryResult{NewTask: rec, LastSeq: seq2}, nil
}

func (s *Store) insertRetriedTask(
	ctx context.Context,
	tx *sql.Tx,
	teamID, oldTaskID, newTaskID string,
	seq int64,
	keyID string,
	rawKey, specBytes []byte,
	src *retrySourceRow,
	createdEventID string,
	now int64,
) (TaskRecord, error) {
	specEnv, err := sealing.SealPayload(randomReader{s.random}, teamSpecRecordType, teamID, newTaskID, "spec", keyID, rawKey, specBytes)
	if err != nil {
		return TaskRecord{}, fmt.Errorf("seal retry task spec: %w", err)
	}
	evEnv, err := sealing.SealPayload(randomReader{s.random}, teamEventRecordType, teamID, createdEventID, string(EventTaskCreated), keyID, rawKey, specBytes)
	if err != nil {
		return TaskRecord{}, fmt.Errorf("seal retry TaskCreated payload: %w", err)
	}
	attempt := src.attempt + 1
	if _, execErr := tx.ExecContext(ctx, `
		INSERT INTO team_tasks (
			task_id, team_id, parent_task_id, hierarchy_role, catalog_role,
			deliverable, depends_on_json, depth, state, failure_code,
			spec_envelope, last_event_seq, created_at, updated_at, ended_at,
			explicit_start, attempt, retry_of, follow_up_of, follow_up_by, follow_up_mode
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, '', ?, ?, ?, ?, NULL, 0, ?, ?, ?, ?, ?)`,
		newTaskID, teamID, src.parentTaskID, string(src.role), src.catalogRole,
		string(src.deliverable), src.dependsJSON, src.depth, string(TaskStateQueued),
		specEnv, seq, now, now, attempt, oldTaskID, src.followUpOf, src.followUpBy, retryFollowUpMode(src.followUpOf),
	); execErr != nil {
		return TaskRecord{}, fmt.Errorf("insert retry task %s: %w", newTaskID, execErr)
	}
	if _, execErr := tx.ExecContext(ctx, `
		INSERT INTO team_task_events (
			team_id, sequence, event_id, task_id, event_type, outcome,
			from_state, to_state, failure_code, payload_envelope, created_at
		) VALUES (?, ?, ?, ?, ?, '', '', ?, '', ?, ?)`,
		teamID, seq, createdEventID, newTaskID, string(EventTaskCreated),
		string(TaskStateQueued), evEnv, now,
	); execErr != nil {
		return TaskRecord{}, fmt.Errorf("insert retry TaskCreated event: %w", execErr)
	}
	var deps []string
	if unmErr := json.Unmarshal([]byte(src.dependsJSON), &deps); unmErr != nil {
		return TaskRecord{}, fmt.Errorf("decode retry depends_on: %w", unmErr)
	}
	return TaskRecord{
		TaskID: newTaskID, TeamID: teamID, ParentTaskID: src.parentTaskID,
		HierarchyRole: src.role, CatalogRole: src.catalogRole, Deliverable: src.deliverable,
		DependsOn: deps, Depth: src.depth, State: TaskStateQueued,
		Attempt: attempt, RetryOf: oldTaskID, LastEventSeq: seq, CreatedAt: now, UpdatedAt: now,
		FollowUpOf: src.followUpOf, FollowUpBy: src.followUpBy, FollowUpMode: retryFollowUpMode(src.followUpOf),
	}, nil
}

// retryFollowUpMode is the mode of a retried follow-up: the retry stays in its
// follow-up chain but is always a new agent, since no session of its own was
// resumable (a retry is not a follow-up and is not counted as one).
func retryFollowUpMode(followUpOf string) string {
	if followUpOf == "" {
		return ""
	}
	return FollowUpFresh
}

func loadRetrySource(ctx context.Context, tx *sql.Tx, teamID, taskID string, allowStopped bool) (retrySourceRow, error) {
	var row retrySourceRow
	var roleStr, delivStr, stateStr string
	err := tx.QueryRowContext(ctx, `
		SELECT parent_task_id, hierarchy_role, catalog_role, deliverable,
		       depends_on_json, depth, state, spec_envelope, attempt, follow_up_of, follow_up_by
		FROM team_tasks WHERE team_id = ? AND task_id = ?`,
		teamID, taskID,
	).Scan(&row.parentTaskID, &roleStr, &row.catalogRole, &delivStr,
		&row.dependsJSON, &row.depth, &stateStr, &row.specEnv, &row.attempt, &row.followUpOf, &row.followUpBy)
	if errors.Is(err, sql.ErrNoRows) {
		return retrySourceRow{}, fmt.Errorf("%w: %s", ErrTaskNotFound, taskID)
	}
	if err != nil {
		return retrySourceRow{}, fmt.Errorf("query retry source task: %w", err)
	}
	row.role = TeamRole(roleStr)
	row.deliverable = TeamDeliverable(delivStr)
	row.state = TaskState(stateStr)
	retryable := row.state == TaskStateFailed || (allowStopped && row.state == TaskStateStopped)
	if !retryable {
		return retrySourceRow{}, fmt.Errorf("%w: only failed tasks can retry (state is %s)", ErrTeamTransition, row.state)
	}
	var existingChild int
	if err := tx.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM team_tasks WHERE team_id = ? AND retry_of = ?`,
		teamID, taskID,
	).Scan(&existingChild); err != nil {
		return retrySourceRow{}, fmt.Errorf("check existing retry child: %w", err)
	}
	if existingChild > 0 {
		return retrySourceRow{}, fmt.Errorf("%w: task %s already retried", ErrTaskExists, taskID)
	}
	if row.role == RoleTeamManager {
		if err := ensureManagerChainChildrenTerminal(ctx, tx, teamID, taskID); err != nil {
			return retrySourceRow{}, err
		}
	}
	return row, nil
}

func ensureManagerChainChildrenTerminal(ctx context.Context, tx *sql.Tx, teamID, taskID string) error {
	cur := taskID
	for range 16 {
		if err := ensureManagerChildrenTerminal(ctx, tx, teamID, cur); err != nil {
			return err
		}
		var prev string
		err := tx.QueryRowContext(ctx,
			`SELECT retry_of FROM team_tasks WHERE team_id = ? AND task_id = ?`,
			teamID, cur,
		).Scan(&prev)
		if err != nil {
			return fmt.Errorf("walk manager retry chain for %s: %w", cur, err)
		}
		if prev == "" {
			return nil
		}
		cur = prev
	}
	return fmt.Errorf("%w: retry chain exceeds bound", ErrTeamInvalidInput)
}

func resolveRetryRoot(ctx context.Context, tx *sql.Tx, teamID, taskID string) (string, error) {
	cur := taskID
	for range 16 {
		var prev string
		err := tx.QueryRowContext(ctx,
			`SELECT retry_of FROM team_tasks WHERE team_id = ? AND task_id = ?`,
			teamID, cur,
		).Scan(&prev)
		if err != nil {
			return "", fmt.Errorf("walk retry chain for %s: %w", cur, err)
		}
		if prev == "" {
			return cur, nil
		}
		cur = prev
	}
	return "", fmt.Errorf("%w: retry chain exceeds bound", ErrTeamInvalidInput)
}

// AppendTeamEvents optimistically appends multiple team or task events and
// their mailbox rows atomically in a single SQLite transaction.
func (s *Store) AppendTeamEvents(ctx context.Context, teamID string, expectedSeq int64, evs []*AppendTeamEventInput) (int64, error) {
	if teamID == "" || expectedSeq < 1 || len(evs) == 0 {
		return 0, fmt.Errorf("%w: team_id, positive expected_seq, and at least one event are required", ErrTeamInvalidInput)
	}
	snap, needVault, err := s.appendEventsGate(evs)
	if err != nil {
		return 0, err
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, fmt.Errorf("begin append team events tx: %w", err)
	}
	defer rollback(ctx, tx)

	meta, err := loadTeamMetaForUpdate(ctx, tx, teamID, expectedSeq)
	if err != nil {
		return 0, err
	}
	seq, err := s.writeTeamEventBatch(ctx, tx, teamID, expectedSeq, meta, evs, s.clock.Now().UnixMilli())
	if err != nil {
		return 0, err
	}
	if err := s.commitTeamTx(ctx, teamID, seq, snap, needVault, tx.Commit); err != nil {
		return 0, err
	}
	return seq, nil
}

func (s *Store) writeTeamEventBatch(
	ctx context.Context,
	tx *sql.Tx,
	teamID string,
	seq int64,
	meta teamMetaRow,
	evs []*AppendTeamEventInput,
	now int64,
) (int64, error) {
	for _, ev := range evs {
		if ev == nil || ev.EventID == "" {
			return 0, fmt.Errorf("%w: each appended event requires an event_id", ErrTeamInvalidInput)
		}
		if !IsValidTeamEventType(ev.EventType) {
			return 0, fmt.Errorf("%w: unknown team event type %q", ErrTeamInvalidInput, ev.EventType)
		}
		seq++
		if writeErr := s.writeAppendedEvent(ctx, tx, teamID, seq, ev, meta, now); writeErr != nil {
			return 0, writeErr
		}
		if ev.TaskID == "" {
			var nextState string
			if qErr := tx.QueryRowContext(ctx, `SELECT state FROM team_records WHERE team_id = ?`, teamID).Scan(&nextState); qErr != nil {
				return 0, fmt.Errorf("reload team state in batch: %w", qErr)
			}
			meta.State = TeamState(nextState)
		}
	}
	return seq, nil
}

func (s *Store) appendEventsGate(evs []*AppendTeamEventInput) (vault.Snapshot, bool, error) {
	for _, ev := range evs {
		if ev == nil {
			continue
		}
		if len(ev.ProtectedPayload) > 0 || len(ev.Mailbox) > 0 {
			snap, err := s.requireUnlockedVault()
			return snap, true, err
		}
	}
	return vault.Snapshot{}, false, nil
}
