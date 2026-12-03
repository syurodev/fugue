package vendorstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/syurodev/fugue/internal/sealing"
)

// maxFollowUpChainWalk bounds the walk from a follow-up to its chain root.
const maxFollowUpChainWalk = 64

// followUpIDMarker joins a chain root and the number of a follow-up in a task
// ID (<root>~f<n>). The channel thread of a follow-up is the thread of its
// chain root, so the two conversations read as one (§5.5, §6.7).
const followUpIDMarker = "~f"

// FollowUpInput describes one atomic follow-up of a done task (orchestration
// §5.5): the new queued task, and when the team is in final_review the
// revision decision that brings it back to active, in one transaction.
type FollowUpInput struct {
	ExpectedSeq    int64
	OldTaskID      string
	CreatedEventID string
	// By is FollowUpByAgent or FollowUpByUser; Mode is FollowUpResumed or
	// FollowUpFresh and Reason the fixed code of why a fresh agent was needed.
	By, Mode, Reason string
	// WorktreePath is the directory a resumed follow-up reuses.
	WorktreePath string
	// Deliverable overrides the old task's when set.
	Deliverable TeamDeliverable
	// ProtectedSpec is the sealed spec of the new task.
	ProtectedSpec []byte
	// ChainLimit, when positive, refuses the follow-up once the chain already
	// holds that many (an agent's limit; the user passes zero).
	ChainLimit int
	// MaxTeamAgents, when positive, enforces the §11 non-lead ceiling (an
	// agent's limit; the user passes zero and is still counted).
	MaxTeamAgents int
	// Revision is the TeamDecided(revision) event the user's follow-up appends
	// first when the team is in final_review; nil otherwise.
	Revision *AppendTeamEventInput
	// Mailbox rows ride the TaskCreated event.
	Mailbox []MailboxEnqueueInput
}

// FollowUpResult returns the new queued task and the chain counts after it.
type FollowUpResult struct {
	NewTask TaskRecord
	LastSeq int64
	// ChainTotal counts every follow-up of the chain including this one;
	// ChainByUser counts the user's among them.
	ChainTotal  int
	ChainByUser int
}

type followUpSource struct {
	parentTaskID string
	role         TeamRole
	catalogRole  string
	deliverable  TeamDeliverable
	depth        int
	state        TaskState
}

type followUpRow struct {
	taskID, followUpOf, by string
}

// FollowUpTask inserts the follow-up of a done task as a new queued task
// (<root>~f<n>, follow_up_of = the old task) with its TaskCreated event, and
// the revision decision first when the team is in final_review. The old task
// stays done. Counting, limits and the insert share one transaction, so two
// concurrent follow-ups never exceed a limit or take the same number.
func (s *Store) FollowUpTask(ctx context.Context, teamID string, in *FollowUpInput) (FollowUpResult, error) {
	if !validFollowUpInput(teamID, in) {
		return FollowUpResult{}, fmt.Errorf("%w: follow-up needs a team, an old task, an event ID, a spec, a caller kind and a mode", ErrTeamInvalidInput)
	}
	snap, err := s.requireUnlockedVault()
	if err != nil {
		return FollowUpResult{}, err
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return FollowUpResult{}, fmt.Errorf("begin follow-up tx: %w", err)
	}
	defer rollback(ctx, tx)

	res, err := s.executeFollowUpTx(ctx, tx, teamID, in)
	if err != nil {
		return FollowUpResult{}, err
	}
	if err = s.commitTeamTx(ctx, teamID, res.LastSeq, snap, true, tx.Commit); err != nil {
		return FollowUpResult{}, err
	}
	return res, nil
}

func validFollowUpInput(teamID string, in *FollowUpInput) bool {
	if in == nil || teamID == "" || in.OldTaskID == "" || in.ExpectedSeq < 1 || in.CreatedEventID == "" || len(in.ProtectedSpec) == 0 {
		return false
	}
	return (in.By == FollowUpByAgent || in.By == FollowUpByUser) && (in.Mode == FollowUpResumed || in.Mode == FollowUpFresh)
}

func (s *Store) executeFollowUpTx(ctx context.Context, tx *sql.Tx, teamID string, in *FollowUpInput) (FollowUpResult, error) {
	meta, src, err := prepareFollowUp(ctx, tx, teamID, in)
	if err != nil {
		return FollowUpResult{}, err
	}
	rootID, total, byUser, err := checkFollowUpLimits(ctx, tx, teamID, in)
	if err != nil {
		return FollowUpResult{}, err
	}
	newID := fmt.Sprintf("%s%s%d", rootID, followUpIDMarker, total+1)
	if len(newID) > 100 {
		return FollowUpResult{}, fmt.Errorf("%w: follow-up task ID is too long", ErrTeamInvalidInput)
	}
	if in.By == FollowUpByUser {
		byUser++
	}
	now := s.clock.Now().UnixMilli()
	seq := meta.LastSeq
	if in.Revision != nil && meta.State == TeamStateFinalReview {
		seq++
		if writeErr := s.writeAppendedEvent(ctx, tx, teamID, seq, in.Revision, meta, now); writeErr != nil {
			return FollowUpResult{}, writeErr
		}
		meta.State = TeamStateActive
	}
	seq++
	rec, err := s.insertFollowUpTask(ctx, tx, teamID, newID, seq, &meta, &src, in, now)
	if err != nil {
		return FollowUpResult{}, err
	}
	if err = bumpTeamAfterInsert(ctx, tx, teamID, seq, 1, now); err != nil {
		return FollowUpResult{}, err
	}
	return FollowUpResult{NewTask: rec, LastSeq: seq, ChainTotal: total + 1, ChainByUser: byUser}, nil
}

// prepareFollowUp loads the locked team and the done source task and checks
// that the team can take a follow-up of it.
func prepareFollowUp(ctx context.Context, tx *sql.Tx, teamID string, in *FollowUpInput) (teamMetaRow, followUpSource, error) {
	meta, err := loadTeamMetaForUpdate(ctx, tx, teamID, in.ExpectedSeq)
	if err != nil {
		return teamMetaRow{}, followUpSource{}, err
	}
	if isTeamTerminal(meta.State) {
		return teamMetaRow{}, followUpSource{}, fmt.Errorf("%w: follow-up on terminal team %s", ErrTeamTerminal, teamID)
	}
	revisable := meta.State == TeamStateFinalReview && in.Revision != nil
	if meta.State != TeamStateActive && !revisable {
		return teamMetaRow{}, followUpSource{}, fmt.Errorf("%w: team %s cannot take a follow-up in state %s", ErrTeamTransition, teamID, meta.State)
	}
	src, err := loadFollowUpSource(ctx, tx, teamID, in.OldTaskID)
	if err != nil {
		return teamMetaRow{}, followUpSource{}, err
	}
	if in.Deliverable != "" {
		if in.Deliverable != DeliverableDiff && in.Deliverable != DeliverableReport && in.Deliverable != DeliverableBoth {
			return teamMetaRow{}, followUpSource{}, fmt.Errorf("%w: invalid deliverable %s", ErrTeamInvalidInput, in.Deliverable)
		}
		src.deliverable = in.Deliverable
	}
	return meta, src, nil
}

// checkFollowUpLimits counts the chain and refuses the follow-up when the
// chain limit or the team agent ceiling is reached.
func checkFollowUpLimits(ctx context.Context, tx *sql.Tx, teamID string, in *FollowUpInput) (rootID string, total, byUser int, err error) {
	rows, err := loadFollowUpRows(ctx, tx, teamID)
	if err != nil {
		return "", 0, 0, err
	}
	rootID, total, byUser, err = followUpChainCounts(ctx, tx, teamID, in.OldTaskID, rows)
	if err != nil {
		return "", 0, 0, err
	}
	if in.ChainLimit > 0 && total >= in.ChainLimit {
		return "", 0, 0, fmt.Errorf("%w: %d >= %d", ErrFollowUpLimitReached, total, in.ChainLimit)
	}
	if err = checkFollowUpAgentCap(ctx, tx, teamID, in.MaxTeamAgents); err != nil {
		return "", 0, 0, err
	}
	return rootID, total, byUser, nil
}

func (s *Store) insertFollowUpTask(
	ctx context.Context, tx *sql.Tx, teamID, newID string, seq int64, meta *teamMetaRow,
	src *followUpSource, in *FollowUpInput, now int64,
) (TaskRecord, error) {
	rawKey, err := s.unwrapTeamKey(teamID, meta.KeyID, meta.WrappedKey)
	if err != nil {
		return TaskRecord{}, err
	}
	defer clear(rawKey)
	specEnv, err := sealing.SealPayload(randomReader{s.random}, teamSpecRecordType, teamID, newID, "spec", meta.KeyID, rawKey, in.ProtectedSpec)
	if err != nil {
		return TaskRecord{}, fmt.Errorf("seal follow-up task spec: %w", err)
	}
	deps := []string{in.OldTaskID}
	depsJSON, err := json.Marshal(deps)
	if err != nil {
		return TaskRecord{}, fmt.Errorf("marshal follow-up depends_on: %w", err)
	}
	if _, execErr := tx.ExecContext(ctx, `
		INSERT INTO team_tasks (
			task_id, team_id, parent_task_id, hierarchy_role, catalog_role,
			deliverable, depends_on_json, depth, state, failure_code,
			spec_envelope, last_event_seq, created_at, updated_at, ended_at,
			explicit_start, follow_up_of, follow_up_by, follow_up_mode, follow_up_reason, worktree_path
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, '', ?, ?, ?, ?, NULL, 0, ?, ?, ?, ?, ?)`,
		newID, teamID, src.parentTaskID, string(src.role), src.catalogRole,
		string(src.deliverable), string(depsJSON), src.depth, string(TaskStateQueued),
		specEnv, seq, now, now, in.OldTaskID, in.By, in.Mode, in.Reason, in.WorktreePath,
	); execErr != nil {
		return TaskRecord{}, fmt.Errorf("insert follow-up task %s: %w", newID, execErr)
	}
	ev := &AppendTeamEventInput{
		EventID: in.CreatedEventID, TaskID: newID, EventType: EventTaskCreated,
		ProtectedPayload: in.ProtectedSpec, Mailbox: in.Mailbox,
	}
	evEnv, err := sealing.SealPayload(randomReader{s.random}, teamEventRecordType, teamID, in.CreatedEventID, string(EventTaskCreated), meta.KeyID, rawKey, in.ProtectedSpec)
	if err != nil {
		return TaskRecord{}, fmt.Errorf("seal follow-up TaskCreated payload: %w", err)
	}
	if _, execErr := tx.ExecContext(ctx, `
		INSERT INTO team_task_events (
			team_id, sequence, event_id, task_id, event_type, outcome,
			from_state, to_state, failure_code, payload_envelope, created_at
		) VALUES (?, ?, ?, ?, ?, '', '', ?, '', ?, ?)`,
		teamID, seq, in.CreatedEventID, newID, string(EventTaskCreated), string(TaskStateQueued), evEnv, now,
	); execErr != nil {
		return TaskRecord{}, fmt.Errorf("insert follow-up TaskCreated event: %w", execErr)
	}
	if err := appendChannelForEvent(ctx, tx, teamID, seq, ev, now); err != nil {
		return TaskRecord{}, err
	}
	if err := s.insertMailboxRows(ctx, tx, teamID, seq, ev.Mailbox, meta.KeyID, rawKey, now); err != nil {
		return TaskRecord{}, err
	}
	return TaskRecord{
		TaskID: newID, TeamID: teamID, ParentTaskID: src.parentTaskID,
		HierarchyRole: src.role, CatalogRole: src.catalogRole, Deliverable: src.deliverable,
		DependsOn: deps, Depth: src.depth, State: TaskStateQueued, Attempt: 1,
		FollowUpOf: in.OldTaskID, FollowUpBy: in.By, FollowUpMode: in.Mode, FollowUpReason: in.Reason,
		WorktreePath: in.WorktreePath, LastEventSeq: seq, CreatedAt: now, UpdatedAt: now,
	}, nil
}

func loadFollowUpSource(ctx context.Context, tx *sql.Tx, teamID, taskID string) (followUpSource, error) {
	var row followUpSource
	var roleStr, delivStr, stateStr string
	err := tx.QueryRowContext(ctx, `
		SELECT parent_task_id, hierarchy_role, catalog_role, deliverable, depth, state
		FROM team_tasks WHERE team_id = ? AND task_id = ?`, teamID, taskID,
	).Scan(&row.parentTaskID, &roleStr, &row.catalogRole, &delivStr, &row.depth, &stateStr)
	if errors.Is(err, sql.ErrNoRows) {
		return followUpSource{}, fmt.Errorf("%w: %s", ErrTaskNotFound, taskID)
	}
	if err != nil {
		return followUpSource{}, fmt.Errorf("query follow-up source task: %w", err)
	}
	row.role, row.deliverable, row.state = TeamRole(roleStr), TeamDeliverable(delivStr), TaskState(stateStr)
	if row.state != TaskStateDone {
		return followUpSource{}, fmt.Errorf("%w: state is %s", ErrTaskNotDone, row.state)
	}
	if row.role != RoleTeamManager && row.role != RoleMember {
		return followUpSource{}, fmt.Errorf("%w: only a team manager or member task can be followed up", ErrTeamInvalidInput)
	}
	return row, nil
}

// loadFollowUpRows reads the follow-up links of the team: every task that
// continues another, retries included so the walk to the root crosses them.
func loadFollowUpRows(ctx context.Context, tx *sql.Tx, teamID string) (map[string]followUpRow, error) {
	rows, err := tx.QueryContext(ctx, `
		SELECT task_id, follow_up_of, follow_up_by FROM team_tasks
		WHERE team_id = ? AND follow_up_of != ''`, teamID)
	if err != nil {
		return nil, fmt.Errorf("query follow-up links: %w", err)
	}
	defer closeRows(ctx, rows)
	out := make(map[string]followUpRow)
	for rows.Next() {
		var r followUpRow
		if scanErr := rows.Scan(&r.taskID, &r.followUpOf, &r.by); scanErr != nil {
			return nil, fmt.Errorf("scan follow-up link: %w", scanErr)
		}
		out[r.taskID] = r
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate follow-up links: %w", err)
	}
	return out, nil
}

// followUpRootOf walks follow-up links from taskID to its chain root.
func followUpRootOf(links map[string]followUpRow, taskID string) (string, error) {
	cur := taskID
	for range maxFollowUpChainWalk {
		link, ok := links[cur]
		if !ok {
			return cur, nil
		}
		cur = link.followUpOf
	}
	return "", fmt.Errorf("%w: follow-up chain exceeds bound", ErrTeamInvalidInput)
}

// followUpChainCounts returns the chain root of oldTaskID (the task without
// follow_up_of) and how many follow-ups the chain holds, how many by the user.
// A retry is not a follow-up: only rows without retry_of are counted.
func followUpChainCounts(ctx context.Context, tx *sql.Tx, teamID, oldTaskID string, links map[string]followUpRow) (string, int, int, error) {
	root, err := followUpRootOf(links, oldTaskID)
	if err != nil {
		return "", 0, 0, err
	}
	retried, err := loadRetriedTaskIDs(ctx, tx, teamID)
	if err != nil {
		return "", 0, 0, err
	}
	var total, byUser int
	for id, link := range links {
		if retried[id] {
			continue
		}
		linkRoot, rootErr := followUpRootOf(links, id)
		if rootErr != nil {
			return "", 0, 0, rootErr
		}
		if linkRoot != root {
			continue
		}
		total++
		if link.by == FollowUpByUser {
			byUser++
		}
	}
	return root, total, byUser, nil
}

// loadRetriedTaskIDs returns the tasks that are retry attempts (retry_of set).
func loadRetriedTaskIDs(ctx context.Context, tx *sql.Tx, teamID string) (map[string]bool, error) {
	rows, err := tx.QueryContext(ctx,
		`SELECT task_id FROM team_tasks WHERE team_id = ? AND follow_up_of != '' AND retry_of != ''`, teamID)
	if err != nil {
		return nil, fmt.Errorf("query retried follow-ups: %w", err)
	}
	defer closeRows(ctx, rows)
	out := make(map[string]bool)
	for rows.Next() {
		var id string
		if scanErr := rows.Scan(&id); scanErr != nil {
			return nil, fmt.Errorf("scan retried follow-up: %w", scanErr)
		}
		out[id] = true
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate retried follow-ups: %w", err)
	}
	return out, nil
}

func checkFollowUpAgentCap(ctx context.Context, tx *sql.Tx, teamID string, maxAgents int) error {
	if maxAgents <= 0 {
		return nil
	}
	var nonLead int
	if err := tx.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM team_tasks WHERE team_id = ? AND hierarchy_role NOT IN ('lead', 'solo')`,
		teamID,
	).Scan(&nonLead); err != nil {
		return fmt.Errorf("count team non-lead tasks: %w", err)
	}
	if nonLead >= maxAgents {
		return fmt.Errorf("%w: %d >= %d", ErrTeamAgentCapReached, nonLead, maxAgents)
	}
	return nil
}
