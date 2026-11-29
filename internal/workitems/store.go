package workitems

import (
	"context"
	"database/sql"
	"errors"
	"log/slog"
	"strconv"
	"strings"
	"sync"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vault"
)

// Store is the single write-path owner for work items (TH-10).
type Store struct {
	db    *sql.DB
	vault *vault.Service
	clk   clock.Clock
	ids   ids.Generator
	roots WorkspaceRootChecker
	sink  EventSink
	log   *slog.Logger
	mu    sync.Mutex
}

// SetEventSink registers a listener for committed work item change events.
func (s *Store) SetEventSink(sink EventSink) {
	s.mu.Lock()
	s.sink = sink
	s.mu.Unlock()
}

func (s *Store) emitChange(ch *Change) {
	if s.sink != nil && ch != nil && ch.Sequence > 0 {
		s.sink.OnWorkItemChange(ch)
	}
}

// NewStore constructs a work items owner store.
func NewStore(
	db *sql.DB,
	v *vault.Service,
	clk clock.Clock,
	gen ids.Generator,
	roots WorkspaceRootChecker,
	log *slog.Logger,
) (*Store, error) {
	if db == nil || clk == nil || gen == nil {
		return nil, errInvalidArg("workitems store requires db, clock, and id generator")
	}
	if log == nil {
		log = slog.Default()
	}
	return &Store{db: db, vault: v, clk: clk, ids: gen, roots: roots, log: log}, nil
}

// CreateLocalItem allocates the next workspace board key and inserts a local
// work item in a single transaction.
func (s *Store) CreateLocalItem(ctx context.Context, in *CreateLocalInput) (WorkItem, error) {
	title, status, err := validateCreateLocalInput(in)
	if err != nil {
		return WorkItem{}, err
	}
	if lockErr := s.requireUnlocked(); lockErr != nil {
		return WorkItem{}, lockErr
	}
	itemID, idErr := s.ids.NewID()
	if idErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "generate work item id", idErr)
	}
	sealedTitle, sealErr := s.sealString(itemBinding(itemID), title)
	if sealErr != nil {
		return WorkItem{}, sealErr
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	now := s.clk.Now().UTC()
	nowMS := now.UnixMilli()
	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "begin create local item", txErr)
	}
	defer rollbackQuietly(tx)

	boardKey, allocErr := s.allocateBoardKeyTx(ctx, tx, in.WorkspaceID, in.WorkspaceName, in.KeyPrefixOverride)
	if allocErr != nil {
		return WorkItem{}, allocErr
	}
	if _, insErr := tx.ExecContext(ctx,
		`INSERT INTO work_items (
			item_id, kind, external_key, external_site, board_key, workspace_id,
			status_category, archived_at, revision, created_at, updated_at, sealed
		) VALUES (?, ?, '', '', ?, ?, ?, NULL, 1, ?, ?, ?)`,
		itemID, string(KindLocal), boardKey, in.WorkspaceID, string(status), nowMS, nowMS, sealedTitle,
	); insErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "insert local work item", insErr)
	}
	ch, evErr := appendEventTx(ctx, tx, itemID, in.WorkspaceID, EventCreated, now)
	if evErr != nil {
		return WorkItem{}, evErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return WorkItem{}, errcode.Wrap(errcode.Internal, "commit create local item", commitErr)
	}
	s.emitChange(&ch)
	return WorkItem{
		ItemID: itemID, Kind: KindLocal, BoardKey: boardKey, WorkspaceID: in.WorkspaceID,
		StatusCategory: status, Revision: 1, CreatedAt: now, UpdatedAt: now, Title: title,
		Roots: []string{}, Links: []Link{}, Steps: []Step{},
	}, nil
}

func validateCreateLocalInput(in *CreateLocalInput) (string, StatusCategory, error) {
	if in == nil || strings.TrimSpace(in.WorkspaceID) == "" {
		return "", "", errInvalidArg("workspace_id is required")
	}
	title := strings.TrimSpace(in.Title)
	if title == "" || utf8.RuneCountInString(title) > MaxTitleChars {
		return "", "", errInvalidArg("title must be between 1 and 500 characters")
	}
	status := in.StatusCategory
	if status == "" {
		status = StatusTodo
	}
	if !isValidStatusCategory(status) {
		return "", "", errInvalidArg("invalid status_category")
	}
	if in.KeyPrefixOverride != "" {
		if err := ValidateKeyPrefix(in.KeyPrefixOverride); err != nil {
			return "", "", err
		}
	}
	return title, status, nil
}

func (s *Store) allocateBoardKeyTx(
	ctx context.Context, tx *sql.Tx, workspaceID, workspaceName, override string,
) (string, error) {
	var curPrefix string
	var nextNum int64
	var rev uint64
	err := tx.QueryRowContext(ctx,
		`SELECT key_prefix, next_number, revision FROM work_item_boards WHERE workspace_id = ?`,
		workspaceID,
	).Scan(&curPrefix, &nextNum, &rev)
	if errors.Is(err, sql.ErrNoRows) {
		prefix := override
		if prefix == "" {
			prefix = DefaultKeyPrefix(workspaceName)
		}
		if _, insErr := tx.ExecContext(ctx,
			`INSERT INTO work_item_boards (workspace_id, key_prefix, next_number, revision) VALUES (?, ?, 2, 1)`,
			workspaceID, prefix,
		); insErr != nil {
			return "", errcode.Wrap(errcode.Internal, "insert work item board", insErr)
		}
		return prefix + "-1", nil
	}
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "query work item board", err)
	}
	effectivePrefix := curPrefix
	if override != "" && override != curPrefix {
		effectivePrefix = override
	}
	res, updErr := tx.ExecContext(ctx,
		`UPDATE work_item_boards SET key_prefix = ?, next_number = ?, revision = ? WHERE workspace_id = ? AND revision = ?`,
		effectivePrefix, nextNum+1, rev+1, workspaceID, rev,
	)
	if updErr != nil {
		return "", errcode.Wrap(errcode.Internal, "update work item board", updErr)
	}
	affected, affErr := res.RowsAffected()
	if affErr != nil {
		return "", errcode.Wrap(errcode.Internal, "board rows affected", affErr)
	}
	if affected == 0 {
		return "", newRevisionConflict("board", rev)
	}
	return effectivePrefix + "-" + strconv.FormatInt(nextNum, 10), nil
}

// GetOrCreateJiraItem returns the existing Jira work item for (site, key) or
// creates a new metadata row if none exists.
func (s *Store) GetOrCreateJiraItem(ctx context.Context, workspaceID, site, key string) (WorkItem, bool, error) {
	if strings.TrimSpace(workspaceID) == "" {
		return WorkItem{}, false, errInvalidArg("workspace_id is required")
	}
	site = strings.ToLower(strings.TrimSpace(site))
	if !isBareHost(site) {
		return WorkItem{}, false, errInvalidArg("site must be a bare host")
	}
	if err := ValidateJiraKey(key); err != nil {
		return WorkItem{}, false, err
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return WorkItem{}, false, errcode.Wrap(errcode.Internal, "begin get or create jira item", txErr)
	}
	defer rollbackQuietly(tx)

	var existingID string
	lookupErr := tx.QueryRowContext(ctx,
		`SELECT item_id FROM work_items WHERE kind = 'jira' AND external_site = ? AND external_key = ?`,
		site, key,
	).Scan(&existingID)
	if lookupErr == nil {
		return s.commitLoadedJiraItemTx(ctx, tx, existingID, false)
	}
	if !errors.Is(lookupErr, sql.ErrNoRows) {
		return WorkItem{}, false, errcode.Wrap(errcode.Internal, "lookup jira work item", lookupErr)
	}

	itemID, idErr := s.ids.NewID()
	if idErr != nil {
		return WorkItem{}, false, errcode.Wrap(errcode.Internal, "generate jira work item id", idErr)
	}
	now := s.clk.Now().UTC()
	nowMS := now.UnixMilli()
	if _, insErr := tx.ExecContext(ctx,
		`INSERT INTO work_items (
			item_id, kind, external_key, external_site, board_key, workspace_id,
			status_category, archived_at, revision, created_at, updated_at, sealed
		) VALUES (?, 'jira', ?, ?, '', ?, 'todo', NULL, 1, ?, ?, x'')`,
		itemID, key, site, workspaceID, nowMS, nowMS,
	); insErr != nil {
		return WorkItem{}, false, errcode.Wrap(errcode.Internal, "insert jira work item", insErr)
	}
	ch, evErr := appendEventTx(ctx, tx, itemID, workspaceID, EventCreated, now)
	if evErr != nil {
		return WorkItem{}, false, evErr
	}
	item, _, commitErr := s.commitLoadedJiraItemTx(ctx, tx, itemID, true)
	if commitErr != nil {
		return WorkItem{}, false, commitErr
	}
	s.emitChange(&ch)
	return item, true, nil
}

func (s *Store) commitLoadedJiraItemTx(ctx context.Context, tx *sql.Tx, itemID string, created bool) (WorkItem, bool, error) {
	item, loadErr := s.loadWorkItemTx(ctx, tx, itemID)
	if loadErr != nil {
		return WorkItem{}, false, loadErr
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return WorkItem{}, false, errcode.Wrap(errcode.Internal, "commit jira item", commitErr)
	}
	return item, created, nil
}

// UpsertSnapshot seals and stores a Jira snapshot if it is newer than the
// existing snapshot (or oauth at the same fetched_at timestamp, §4).
func (s *Store) UpsertSnapshot(ctx context.Context, itemID string, snap *Snapshot) error {
	if err := validateSnapshot(snap); err != nil {
		return err
	}
	if lockErr := s.requireUnlocked(); lockErr != nil {
		return lockErr
	}
	sealed, sealErr := s.sealSnapshotPayload(itemID, snap)
	if sealErr != nil {
		return sealErr
	}
	return s.commitSnapshotTx(ctx, itemID, snap, sealed)
}

func validateSnapshot(snap *Snapshot) error {
	if snap == nil || (snap.Source != SourceOAuth && snap.Source != SourceTranscript) || !isValidStatusCategory(snap.StatusCategory) {
		return errInvalidArg("invalid snapshot")
	}
	return nil
}

func (s *Store) commitSnapshotTx(ctx context.Context, itemID string, snap *Snapshot, sealed []byte) error {
	s.mu.Lock()
	defer s.mu.Unlock()

	tx, txErr := s.db.BeginTx(ctx, nil)
	if txErr != nil {
		return errcode.Wrap(errcode.Internal, "begin upsert snapshot", txErr)
	}
	defer rollbackQuietly(tx)

	workspaceID, kindErr := checkJiraKindTx(ctx, tx, itemID)
	if kindErr != nil {
		return kindErr
	}
	updated, snapErr := upsertSnapshotRowTx(ctx, tx, itemID, snap, sealed)
	if snapErr != nil {
		return snapErr
	}
	var ch Change
	if updated {
		now := s.clk.Now().UTC()
		if _, updErr := tx.ExecContext(ctx,
			`UPDATE work_items SET status_category = ?, updated_at = ?, revision = revision + 1 WHERE item_id = ?`,
			string(snap.StatusCategory), now.UnixMilli(), itemID,
		); updErr != nil {
			return errcode.Wrap(errcode.Internal, "update item status from snapshot", updErr)
		}
		var evErr error
		ch, evErr = appendEventTx(ctx, tx, itemID, workspaceID, EventSnapshotUpdated, now)
		if evErr != nil {
			return evErr
		}
	}
	if commitErr := tx.Commit(); commitErr != nil {
		return errcode.Wrap(errcode.Internal, "commit upsert snapshot", commitErr)
	}
	s.emitChange(&ch)
	return nil
}

func checkJiraKindTx(ctx context.Context, tx *sql.Tx, itemID string) (string, error) {
	var kindStr, workspaceID string
	err := tx.QueryRowContext(ctx, `SELECT kind, workspace_id FROM work_items WHERE item_id = ?`, itemID).Scan(&kindStr, &workspaceID)
	if errors.Is(err, sql.ErrNoRows) {
		return "", errNotFound("work item not found")
	}
	if err != nil {
		return "", errcode.Wrap(errcode.Internal, "query item for snapshot", err)
	}
	if Kind(kindStr) != KindJira {
		return "", errInvalidArg("snapshots apply only to jira work items")
	}
	return workspaceID, nil
}

func upsertSnapshotRowTx(ctx context.Context, tx *sql.Tx, itemID string, snap *Snapshot, sealed []byte) (bool, error) {
	fetchedMS := snap.FetchedAt.UTC().UnixMilli()
	var curSource string
	var curFetchedMS int64
	err := tx.QueryRowContext(ctx,
		`SELECT source, fetched_at FROM work_item_snapshots WHERE item_id = ?`, itemID,
	).Scan(&curSource, &curFetchedMS)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		if _, insErr := tx.ExecContext(ctx,
			`INSERT INTO work_item_snapshots (item_id, source, status_name, status_category, fetched_at, sealed) VALUES (?, ?, ?, ?, ?, ?)`,
			itemID, string(snap.Source), snap.StatusName, string(snap.StatusCategory), fetchedMS, sealed,
		); insErr != nil {
			return false, errcode.Wrap(errcode.Internal, "insert snapshot", insErr)
		}
		return true, nil
	case err != nil:
		return false, errcode.Wrap(errcode.Internal, "query existing snapshot", err)
	case fetchedMS < curFetchedMS:
		return false, nil
	case fetchedMS == curFetchedMS && (snap.Source != SourceOAuth || curSource != string(SourceTranscript)):
		return false, nil
	default:
		if _, updErr := tx.ExecContext(ctx,
			`UPDATE work_item_snapshots SET source = ?, status_name = ?, status_category = ?, fetched_at = ?, sealed = ? WHERE item_id = ?`,
			string(snap.Source), snap.StatusName, string(snap.StatusCategory), fetchedMS, sealed, itemID,
		); updErr != nil {
			return false, errcode.Wrap(errcode.Internal, "update snapshot", updErr)
		}
		return true, nil
	}
}

func isValidStatusCategory(s StatusCategory) bool {
	return s == StatusTodo || s == StatusInProgress || s == StatusDone
}

func rollbackQuietly(tx *sql.Tx) {
	if tx == nil {
		return
	}
	if err := tx.Rollback(); err != nil {
		return
	}
}

func closeRows(ctx context.Context, log *slog.Logger, rows *sql.Rows) {
	if err := rows.Close(); err != nil {
		log.WarnContext(ctx, "close workitems rows", "error_code", string(errcode.CodeOf(err)))
	}
}
