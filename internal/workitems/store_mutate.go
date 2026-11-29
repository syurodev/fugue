package workitems

import (
	"context"
	"database/sql"
	"errors"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

type sealedStepRow struct {
	stepID  string
	pos     int
	doneInt int
	sealed  []byte
}

// UpdateSteps replaces a work item's checklist steps with optimistic revision CAS.
func (s *Store) UpdateSteps(ctx context.Context, itemID string, expectedRevision uint64, steps []StepInput) (WorkItem, error) {
	if len(steps) > MaxSteps {
		return WorkItem{}, errInvalidArg("steps count exceeds 100")
	}
	if lockErr := s.requireUnlocked(); lockErr != nil {
		return WorkItem{}, lockErr
	}
	prepared, prepErr := s.prepareSealedSteps(steps)
	if prepErr != nil {
		return WorkItem{}, prepErr
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin update steps", txErr)
	}
	defer rollbackQuietly(tx)

	if revErr := checkItemRevisionTx(ctx, tx, itemID, expectedRevision); revErr != nil {
		return WorkItem{}, revErr
	}
	if _, delErr := tx.ExecContext(ctx, `DELETE FROM work_item_steps WHERE item_id = ?`, itemID); delErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "clear work item steps", delErr)
	}
	for _, st := range prepared {
		if _, insErr := tx.ExecContext(ctx,
			`INSERT INTO work_item_steps (step_id, item_id, position, done, sealed) VALUES (?, ?, ?, ?, ?)`,
			st.stepID, itemID, st.pos, st.doneInt, st.sealed,
		); insErr != nil {
			return WorkItem{}, errcode.Wrap(errcode.Internal, "insert work item step", insErr)
		}
	}
	return s.bumpLoadCommitTx(ctx, tx, itemID, expectedRevision, EventStepsUpdated)
}

func (s *Store) prepareSealedSteps(steps []StepInput) ([]sealedStepRow, error) {
	prepared := make([]sealedStepRow, 0, len(steps))
	for i, st := range steps {
		content := strings.TrimSpace(st.Content)
		rc := utf8.RuneCountInString(content)
		if rc < 1 || rc > MaxStepChars {
			return nil, errInvalidArg("step content must be between 1 and 300 characters")
		}
		stepID := st.StepID
		if stepID == "" {
			var idErr error
			stepID, idErr = s.ids.NewID()
			if idErr != nil {
				return nil, errcode.Wrap(errcode.Internal, "generate step id", idErr)
			}
		}
		sealed, sealErr := s.sealString(stepBinding(stepID), content)
		if sealErr != nil {
			return nil, sealErr
		}
		doneInt := 0
		if st.Done {
			doneInt = 1
		}
		prepared = append(prepared, sealedStepRow{stepID: stepID, pos: i, doneInt: doneInt, sealed: sealed})
	}
	return prepared, nil
}

// UpdateNote seals and updates a work item's markdown note with CAS on the
// note's revision (0 when creating the first note).
func (s *Store) UpdateNote(ctx context.Context, itemID string, expectedRevision uint64, markdown string) (Note, error) {
	if len(markdown) > MaxNoteBytes {
		return Note{}, errInvalidArg("note exceeds 64 KiB limit")
	}
	if lockErr := s.requireUnlocked(); lockErr != nil {
		return Note{}, lockErr
	}
	sealed, sealErr := s.sealString(noteBinding(itemID), markdown)
	if sealErr != nil {
		return Note{}, sealErr
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return Note{}, errcode.Wrap(errcode.Internal, "begin update note", txErr)
	}
	defer rollbackQuietly(tx)

	workspaceID, existErr := ensureItemExistsTx(ctx, tx, itemID)
	if existErr != nil {
		return Note{}, existErr
	}
	nextRev, noteErr := upsertNoteTx(ctx, tx, itemID, expectedRevision, sealed)
	if noteErr != nil {
		return Note{}, noteErr
	}
	now := s.clk.Now().UTC()
	if _, updErr := tx.ExecContext(ctx, `UPDATE work_items SET updated_at = ? WHERE item_id = ?`, now.UnixMilli(), itemID); updErr != nil {
		return Note{}, errcode.Wrap(errcode.Internal, "touch work item updated_at", updErr)
	}
	ch, evErr := appendEventTx(ctx, tx, itemID, workspaceID, EventNoteUpdated, now)
	if evErr != nil {
		return Note{}, evErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return Note{}, errcode.Wrap(errcode.Internal, "commit update note", commitErr)
	}
	s.emitChange(&ch)
	return Note{Revision: nextRev, Markdown: markdown}, nil
}

func upsertNoteTx(ctx context.Context, tx *sql.Tx, itemID string, expectedRevision uint64, sealed []byte) (uint64, error) {
	var curRev uint64
	err := tx.QueryRowContext(ctx, `SELECT revision FROM work_item_notes WHERE item_id = ?`, itemID).Scan(&curRev)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		if expectedRevision != 0 {
			return 0, newRevisionConflict("note", 0)
		}
		if _, insErr := tx.ExecContext(ctx,
			`INSERT INTO work_item_notes (item_id, revision, sealed) VALUES (?, 1, ?)`,
			itemID, sealed,
		); insErr != nil {
			return 0, errcode.Wrap(errcode.Internal, "insert work item note", insErr)
		}
		return 1, nil
	case err != nil:
		return 0, errcode.Wrap(errcode.Internal, "query note revision", err)
	case expectedRevision != curRev:
		return 0, newRevisionConflict("note", curRev)
	default:
		nextRev := curRev + 1
		if _, updErr := tx.ExecContext(ctx,
			`UPDATE work_item_notes SET revision = ?, sealed = ? WHERE item_id = ? AND revision = ?`,
			nextRev, sealed, itemID, curRev,
		); updErr != nil {
			return 0, errcode.Wrap(errcode.Internal, "update work item note", updErr)
		}
		return nextRev, nil
	}
}

// SetLocalStatus updates status_category for a local work item with CAS.
func (s *Store) SetLocalStatus(ctx context.Context, itemID string, expectedRevision uint64, status StatusCategory) (WorkItem, error) {
	if !isValidStatusCategory(status) {
		return WorkItem{}, errInvalidArg("invalid status_category")
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin set local status", txErr)
	}
	defer rollbackQuietly(tx)

	var kindStr string
	var curRev uint64
	qErr := tx.QueryRowContext(ctx, `SELECT kind, revision FROM work_items WHERE item_id = ?`, itemID).Scan(&kindStr, &curRev)
	if errors.Is(qErr, sql.ErrNoRows) {
		return WorkItem{}, errNotFound("work item not found")
	}
	if qErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "query item for status", qErr)
	}
	if Kind(kindStr) != KindLocal {
		return WorkItem{}, errInvalidArg("cannot set local status on a jira work item")
	}
	if curRev != expectedRevision {
		return WorkItem{}, newRevisionConflict("work item", curRev)
	}

	nowMS := s.clk.Now().UTC().UnixMilli()
	if _, updErr := tx.ExecContext(ctx,
		`UPDATE work_items SET status_category = ?, revision = ?, updated_at = ? WHERE item_id = ? AND revision = ?`,
		string(status), expectedRevision+1, nowMS, itemID, expectedRevision,
	); updErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "update local status", updErr)
	}
	return s.loadAndCommitItemTx(ctx, tx, itemID, EventStatusUpdated)
}

// ArchiveWorkItem marks a work item as archived while preserving links, steps, and note (TH-07).
func (s *Store) ArchiveWorkItem(ctx context.Context, itemID string, expectedRevision uint64) (WorkItem, error) {
	return s.setArchivedState(ctx, itemID, expectedRevision, true)
}

// RestoreWorkItem clears archived_at while preserving links, steps, and note (TH-07).
func (s *Store) RestoreWorkItem(ctx context.Context, itemID string, expectedRevision uint64) (WorkItem, error) {
	return s.setArchivedState(ctx, itemID, expectedRevision, false)
}

func (s *Store) setArchivedState(ctx context.Context, itemID string, expectedRevision uint64, archive bool) (WorkItem, error) {
	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin archive state", txErr)
	}
	defer rollbackQuietly(tx)

	if revErr := checkItemRevisionTx(ctx, tx, itemID, expectedRevision); revErr != nil {
		return WorkItem{}, revErr
	}

	nowMS := s.clk.Now().UTC().UnixMilli()
	var archivedVal any
	if archive {
		archivedVal = nowMS
	}
	if _, updErr := tx.ExecContext(ctx,
		`UPDATE work_items SET archived_at = ?, revision = ?, updated_at = ? WHERE item_id = ? AND revision = ?`,
		archivedVal, expectedRevision+1, nowMS, itemID, expectedRevision,
	); updErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "update archive state", updErr)
	}
	eventKind := EventRestored
	if archive {
		eventKind = EventArchived
	}
	return s.loadAndCommitItemTx(ctx, tx, itemID, eventKind)
}

// SetRoots replaces the work item's required roots after validating every root
// belongs to the item's workspace. If any root is invalid, nothing is written.
func (s *Store) SetRoots(ctx context.Context, itemID string, expectedRevision uint64, roots []string) (WorkItem, error) {
	deduped, normErr := normalizeRoots(roots)
	if normErr != nil {
		return WorkItem{}, normErr
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	workspaceID, revErr := s.checkItemRevisionDirect(ctx, itemID, expectedRevision)
	if revErr != nil {
		return WorkItem{}, revErr
	}
	if valErr := s.validateWorkspaceRoots(ctx, workspaceID, deduped); valErr != nil {
		return WorkItem{}, valErr
	}

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin set roots", txErr)
	}
	defer rollbackQuietly(tx)

	if chkErr := checkItemRevisionTx(ctx, tx, itemID, expectedRevision); chkErr != nil {
		return WorkItem{}, chkErr
	}
	if _, delErr := tx.ExecContext(ctx, `DELETE FROM work_item_roots WHERE item_id = ?`, itemID); delErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "clear work item roots", delErr)
	}
	for _, r := range deduped {
		if _, insErr := tx.ExecContext(ctx, `INSERT INTO work_item_roots (item_id, root_name) VALUES (?, ?)`, itemID, r); insErr != nil {
			return WorkItem{}, errcode.Wrap(errcode.Internal, "insert work item root", insErr)
		}
	}
	return s.bumpLoadCommitTx(ctx, tx, itemID, expectedRevision, EventRootsUpdated)
}

func normalizeRoots(roots []string) ([]string, error) {
	deduped := make([]string, 0, len(roots))
	for _, r := range roots {
		r = strings.TrimSpace(r)
		if r == "" {
			return nil, errInvalidArg("root name cannot be empty")
		}
		if !slices.Contains(deduped, r) {
			deduped = append(deduped, r)
		}
	}
	return deduped, nil
}

func (s *Store) checkItemRevisionDirect(ctx context.Context, itemID string, expectedRevision uint64) (string, error) {
	var workspaceID string
	var curRev uint64
	err := s.db.QueryRowContext(ctx, `SELECT workspace_id, revision FROM work_items WHERE item_id = ?`, itemID).Scan(&workspaceID, &curRev)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errNotFound("work item not found")
	}
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "query item for set roots", err)
	}
	if curRev != expectedRevision {
		return "", newRevisionConflict("work item", curRev)
	}
	return workspaceID, nil
}

func (s *Store) validateWorkspaceRoots(ctx context.Context, workspaceID string, roots []string) error {
	if len(roots) == 0 {
		return nil
	}
	if s.roots == nil {
		return errRootNotInWorkspace(roots[0])
	}
	for _, r := range roots {
		ok, chkErr := s.roots.HasRoot(ctx, workspaceID, r)
		if chkErr != nil {
			return errcode.Wrap(errcode.Internal, "check workspace root", chkErr)
		}
		if !ok {
			return errRootNotInWorkspace(r)
		}
	}
	return nil
}

// SetBoardKeyPrefix updates the workspace board's key_prefix with revision CAS.
// Existing local items retain their board_key created before this change.
func (s *Store) SetBoardKeyPrefix(ctx context.Context, workspaceID, prefix string, expectedRevision uint64) (Board, error) {
	if strings.TrimSpace(workspaceID) == "" {
		return Board{}, errInvalidArg("workspace_id is required")
	}
	if keyErr := ValidateKeyPrefix(prefix); keyErr != nil {
		return Board{}, keyErr
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return Board{}, errcode.Wrap(errcode.Internal, "begin set board prefix", txErr)
	}
	defer rollbackQuietly(tx)

	var b Board
	qErr := tx.QueryRowContext(ctx,
		`SELECT workspace_id, key_prefix, next_number, revision FROM work_item_boards WHERE workspace_id = ?`,
		workspaceID,
	).Scan(&b.WorkspaceID, &b.KeyPrefix, &b.NextNumber, &b.Revision)
	if errors.Is(qErr, sql.ErrNoRows) {
		return Board{}, errNotFound("work item board not found")
	}
	if qErr != nil {
		return Board{}, errcode.Wrap(errcode.Internal, "query board for prefix update", qErr)
	}
	if b.Revision != expectedRevision {
		return Board{}, newRevisionConflict("board", b.Revision)
	}

	nextRev := b.Revision + 1
	if _, updErr := tx.ExecContext(ctx,
		`UPDATE work_item_boards SET key_prefix = ?, revision = ? WHERE workspace_id = ? AND revision = ?`,
		prefix, nextRev, workspaceID, expectedRevision,
	); updErr != nil {
		return Board{}, errcode.Wrap(errcode.Internal, "update board prefix", updErr)
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return Board{}, errcode.Wrap(errcode.Internal, "commit board prefix", commitErr)
	}
	b.KeyPrefix = prefix
	b.Revision = nextRev
	return b, nil
}

func (s *Store) bumpLoadCommitTx(ctx context.Context, tx *sql.Tx, itemID string, expectedRevision uint64, eventKind string) (WorkItem, error) {
	if bumpErr := bumpItemRevisionTx(ctx, tx, itemID, expectedRevision, s.clk.Now().UTC().UnixMilli()); bumpErr != nil {
		return WorkItem{}, bumpErr
	}
	return s.loadAndCommitItemTx(ctx, tx, itemID, eventKind)
}

func (s *Store) loadAndCommitItemTx(ctx context.Context, tx *sql.Tx, itemID, eventKind string) (WorkItem, error) {
	item, loadErr := s.loadWorkItemTx(ctx, tx, itemID)
	if loadErr != nil {
		return WorkItem{}, loadErr
	}
	var ch Change
	if eventKind != "" {
		var evErr error
		ch, evErr = appendEventTx(ctx, tx, itemID, item.WorkspaceID, eventKind, s.clk.Now().UTC())
		if evErr != nil {
			return WorkItem{}, evErr
		}
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "commit work item", commitErr)
	}
	s.emitChange(&ch)
	return item, nil
}

func ensureItemExistsTx(ctx context.Context, tx *sql.Tx, itemID string) (string, error) {
	var workspaceID string
	err := tx.QueryRowContext(ctx, `SELECT workspace_id FROM work_items WHERE item_id = ?`, itemID).Scan(&workspaceID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errNotFound("work item not found")
	}
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "check work item existence", err)
	}
	return workspaceID, nil
}

func checkItemRevisionTx(ctx context.Context, tx *sql.Tx, itemID string, expected uint64) error {
	var cur uint64
	err := tx.QueryRowContext(ctx, `SELECT revision FROM work_items WHERE item_id = ?`, itemID).Scan(&cur)
	if errors.Is(err, sql.ErrNoRows) {
		return errNotFound("work item not found")
	}
	if err != nil {
		return errcode.Wrap(errcode.Internal, "query work item revision", err)
	}
	if cur != expected {
		return newRevisionConflict("work item", cur)
	}
	return nil
}

func bumpItemRevisionTx(ctx context.Context, tx *sql.Tx, itemID string, expected uint64, nowMS int64) error {
	res, err := tx.ExecContext(ctx,
		`UPDATE work_items SET revision = ?, updated_at = ? WHERE item_id = ? AND revision = ?`,
		expected+1, nowMS, itemID, expected,
	)
	if err != nil {
		return errcode.Wrap(errcode.Internal, "bump work item revision", err)
	}
	n, affErr := res.RowsAffected()
	if affErr != nil {
		return errcode.Wrap(errcode.Internal, "work item rows affected", affErr)
	}
	if n == 0 {
		return newRevisionConflict("work item", expected)
	}
	return nil
}

func isValidTargetKind(k LinkTargetKind) bool {
	return k == TargetSession || k == TargetTeam || k == TargetBranch || k == TargetPR
}

func isValidLinkSource(s LinkSource) bool {
	switch s {
	case LinkSourcePrompt, LinkSourceMCPRead, LinkSourceBranch, LinkSourcePR,
		LinkSourceMention, LinkSourceManual, LinkSourceTeamProposal, LinkSourceTeamTask:
		return true
	default:
		return false
	}
}
